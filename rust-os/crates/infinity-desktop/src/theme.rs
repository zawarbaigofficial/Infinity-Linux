// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
#![allow(float_literal_f32_fallback)]
//! Modern Windows 11 inspired theme for the Infinity OS desktop shell.
//!
//! All surfaces use solid or alpha-tinted `Color32` fills and thin vector
//! strokes, so the Pixman software renderer stays fast on real laptops.

use eframe::egui::{
    self, Color32, FontFamily, FontId, Margin, Pos2, Rect, Rounding, Shadow, Stroke, TextStyle, Vec2,
};

pub const CANVAS: Color32 = Color32::from_rgb(0x0F, 0x11, 0x17);
pub const SURFACE: Color32 = Color32::from_rgb(0x18, 0x1B, 0x24);
pub const ELEVATED: Color32 = Color32::from_rgb(0x22, 0x26, 0x34);
pub const HOVER: Color32 = Color32::from_rgb(0x2A, 0x30, 0x44);
pub const ACTIVE: Color32 = Color32::from_rgb(0x34, 0x3C, 0x54);
pub const TERMINAL_BG: Color32 = Color32::from_rgb(0x0D, 0x10, 0x17);
pub const BORDER: Color32 = Color32::from_rgba_premultiplied(22, 22, 22, 22);
pub const BORDER_STRONG: Color32 = Color32::from_rgba_premultiplied(38, 38, 38, 38);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xEC, 0xF5);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x9A, 0xA4, 0xB8);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(0x63, 0xE2, 0xFF);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);

pub fn window_shadow() -> Shadow {
    Shadow {
        offset: Vec2::new(0.0, 10.0),
        blur: 28.0,
        spread: 0.0,
        color: Color32::from_black_alpha(120),
    }
}

pub fn popup_shadow() -> Shadow {
    Shadow {
        offset: Vec2::new(0.0, 8.0),
        blur: 24.0,
        spread: 0.0,
        color: Color32::from_black_alpha(110),
    }
}

/// Taskbar/popup colours for one colour mode. Dark is the original shell
/// look; light is a Windows 11 style pale taskbar with dark text.
#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub panel: Color32,
    pub popup: Color32,
    pub surface: Color32,
    pub elevated: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub acrylic: Color32,
    pub panel_acrylic: Color32,
    pub menu_hover: Color32,
    pub separator: Color32,
}

pub fn palette(light: bool) -> Palette {
    if light {
        Palette {
            light: true,
            panel: Color32::from_rgb(0xF3, 0xF5, 0xFA),
            popup: Color32::from_rgb(0xFA, 0xFB, 0xFE),
            surface: Color32::from_rgb(0xED, 0xF0, 0xF7),
            elevated: Color32::from_rgb(0xE1, 0xE7, 0xF2),
            hover: Color32::from_rgb(0xD5, 0xDE, 0xEE),
            text: Color32::from_rgb(0x1B, 0x22, 0x30),
            text_dim: Color32::from_rgb(0x5A, 0x65, 0x78),
            border: Color32::from_rgba_premultiplied(24, 28, 40, 24),
            border_strong: Color32::from_rgba_premultiplied(40, 48, 68, 40),
            acrylic: Color32::from_rgba_unmultiplied(0xF3, 0xF5, 0xFA, 235),
            panel_acrylic: Color32::from_rgba_unmultiplied(0xFA, 0xFB, 0xFE, 238),
            menu_hover: Color32::from_rgba_unmultiplied(0xD5, 0xDE, 0xEE, 200),
            separator: Color32::from_rgba_premultiplied(200, 200, 200, 100),
        }
    } else {
        Palette {
            light: false,
            panel: Color32::from_rgb(15, 18, 28),
            popup: Color32::from_rgb(18, 22, 34),
            surface: SURFACE,
            elevated: ELEVATED,
            hover: HOVER,
            text: TEXT,
            text_dim: TEXT_DIM,
            border: BORDER,
            border_strong: BORDER_STRONG,
            acrylic: Color32::from_rgba_unmultiplied(0x0F, 0x11, 0x17, 232),
            panel_acrylic: Color32::from_rgba_unmultiplied(0x18, 0x1B, 0x24, 238),
            menu_hover: Color32::from_rgba_unmultiplied(0x2A, 0x30, 0x44, 200),
            separator: Color32::from_rgba_premultiplied(100, 100, 100, 100),
        }
    }
}

/// Smooth-only modern theme palette (taskbar floating pill mode). Classic style
/// and classic palette remain entirely unchanged. This palette provides high-contrast
/// accessible surfaces and strong borders tailored for the floating smooth pill aesthetic.
pub fn smooth_palette(light: bool) -> Palette {
    if light {
        Palette {
            light: true,
            panel: Color32::from_rgb(0xF8, 0xFA, 0xFF),
            popup: Color32::from_rgb(0xFA, 0xFB, 0xFE),
            surface: Color32::from_rgb(0xF0, 0xF2, 0xF9),
            elevated: Color32::from_rgb(0xE0, 0xE7, 0xF5),
            hover: Color32::from_rgb(0xD0, 0xD9, 0xEF),
            text: Color32::from_rgb(0x0F, 0x17, 0x2A),
            text_dim: Color32::from_rgb(0x3F, 0x4C, 0x63),
            border: Color32::from_rgba_unmultiplied(0x3F, 0x4C, 0x63, 90),
            border_strong: Color32::from_rgba_unmultiplied(0x3F, 0x4C, 0x63, 150),
            acrylic: Color32::from_rgba_unmultiplied(0xF8, 0xFA, 0xFF, 240),
            panel_acrylic: Color32::from_rgba_unmultiplied(0xF8, 0xFA, 0xFF, 245),
            menu_hover: Color32::from_rgba_unmultiplied(0xD0, 0xD9, 0xEF, 200),
            separator: Color32::from_rgba_unmultiplied(0x3F, 0x4C, 0x63, 70),
        }
    } else {
        Palette {
            light: false,
            panel: Color32::from_rgb(0x0A, 0x0E, 0x1A),
            popup: Color32::from_rgb(0x0F, 0x14, 0x20),
            surface: Color32::from_rgb(0x1A, 0x1F, 0x2C),
            elevated: Color32::from_rgb(0x25, 0x2B, 0x3A),
            hover: Color32::from_rgb(0x30, 0x37, 0x48),
            text: Color32::from_rgb(0xF1, 0xF5, 0xF9),
            text_dim: Color32::from_rgb(0xB6, 0xC2, 0xD6),
            border: Color32::from_rgba_unmultiplied(0xB6, 0xC2, 0xD6, 90),
            border_strong: Color32::from_rgba_unmultiplied(0xB6, 0xC2, 0xD6, 150),
            acrylic: Color32::from_rgba_unmultiplied(0x0A, 0x0E, 0x1A, 240),
            panel_acrylic: Color32::from_rgba_unmultiplied(0x0A, 0x0E, 0x1A, 245),
            menu_hover: Color32::from_rgba_unmultiplied(0x30, 0x37, 0x48, 200),
            separator: Color32::from_rgba_unmultiplied(0xB6, 0xC2, 0xD6, 70),
        }
    }
}

/// Glass tint applied on top of the smooth/classic palette when the
/// `taskbar_glass` setting is not "default". Fills become translucent glass
/// colours, borders become bright/shiny and text follows the glass for
/// contrast (white glass -> dark text, dark/coloured glass -> light text).
pub fn glass_palette(base: Palette, glass: &str) -> Palette {
    let mut p = base;
    match glass {
        "default" | "" => p,
        "transparent" => {
            let tint = if p.light {
                Color32::from_rgb(240, 245, 250)
            } else {
                Color32::from_rgb(18, 24, 36)
            };
            let mix_factor = if p.light { 0.15 } else { 0.25 };
            let mix_c = |c: Color32, f: f32, a: u8| {
                Color32::from_rgba_unmultiplied(
                    ((c.r() as f32 * (1.0 - f) + tint.r() as f32 * f)) as u8,
                    ((c.g() as f32 * (1.0 - f) + tint.g() as f32 * f)) as u8,
                    ((c.b() as f32 * (1.0 - f) + tint.b() as f32 * f)) as u8,
                    a,
                )
            };
            p.panel_acrylic = mix_c(p.panel, mix_factor, 95);
            p.panel = p.panel_acrylic;
            p.acrylic = mix_c(p.surface, mix_factor, 105);
            p.popup = mix_c(p.popup, mix_factor, 120);
            p.surface = mix_c(p.surface, mix_factor, 110);
            p.elevated = mix_c(p.elevated, mix_factor, 130);
            p.hover = mix_c(p.hover, mix_factor, 150);
            p.menu_hover = mix_c(p.menu_hover, mix_factor, 140);
            p.border = if p.light {
                Color32::from_rgba_unmultiplied(40, 50, 70, 70)
            } else {
                Color32::from_rgba_unmultiplied(220, 230, 255, 60)
            };
            p.border_strong = if p.light {
                Color32::from_rgba_unmultiplied(20, 30, 50, 120)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 190)
            };
            p.separator = if p.light {
                Color32::from_rgba_unmultiplied(30, 40, 60, 90)
            } else {
                Color32::from_rgba_unmultiplied(200, 215, 240, 90)
            };
            p
        }
        "pink" => {
            p.panel_acrylic = Color32::from_rgba_unmultiplied(0xF7, 0xB8, 0xD8, 160);
            p.acrylic = Color32::from_rgba_unmultiplied(0xF6, 0xB2, 0xD4, 165);
            p.popup = Color32::from_rgba_unmultiplied(0xF9, 0xC4, 0xDF, 170);
            p.surface = Color32::from_rgba_unmultiplied(0xF4, 0xAE, 0xD0, 165);
            p.elevated = Color32::from_rgba_unmultiplied(0xFB, 0xCC, 0xE4, 175);
            p.hover = Color32::from_rgba_unmultiplied(0xFD, 0xDB, 0xEB, 190);
            p.menu_hover = Color32::from_rgba_unmultiplied(0xFD, 0xDB, 0xEB, 185);
            p.border_strong = Color32::from_rgba_unmultiplied(0xFF, 0xE9, 0xF4, 210);
            p.separator = Color32::from_rgba_unmultiplied(0xB8, 0x54, 0x8A, 110);
            // Pale pink: dark text stays readable.
            p.text = Color32::from_rgb(0x3D, 0x12, 0x28);
            p.text_dim = Color32::from_rgb(0x6E, 0x2E, 0x50);
            p.light = true;
            p
        }
        "blue" => {
            p.panel_acrylic = Color32::from_rgba_unmultiplied(0x1C, 0x3A, 0x6E, 170);
            p.acrylic = Color32::from_rgba_unmultiplied(0x18, 0x33, 0x64, 175);
            p.popup = Color32::from_rgba_unmultiplied(0x20, 0x40, 0x78, 180);
            p.surface = Color32::from_rgba_unmultiplied(0x19, 0x36, 0x66, 170);
            p.elevated = Color32::from_rgba_unmultiplied(0x28, 0x4A, 0x84, 185);
            p.hover = Color32::from_rgba_unmultiplied(0x30, 0x56, 0x94, 195);
            p.menu_hover = Color32::from_rgba_unmultiplied(0x30, 0x56, 0x94, 190);
            p.border_strong = Color32::from_rgba_unmultiplied(0x9E, 0xC8, 0xFF, 200);
            p.separator = Color32::from_rgba_unmultiplied(0x9E, 0xC8, 0xFF, 100);
            p.text = Color32::from_rgb(0xEC, 0xF4, 0xFE);
            p.text_dim = Color32::from_rgb(0xB6, 0xCE, 0xEC);
            p.light = false;
            p
        }
        "white" => {
            p.panel_acrylic = Color32::from_rgba_unmultiplied(0xF4, 0xF6, 0xFA, 200);
            p.acrylic = Color32::from_rgba_unmultiplied(0xF0, 0xF3, 0xF8, 200);
            p.popup = Color32::from_rgba_unmultiplied(0xF8, 0xFA, 0xFD, 205);
            p.surface = Color32::from_rgba_unmultiplied(0xE9, 0xED, 0xF4, 195);
            p.elevated = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 210);
            p.hover = Color32::from_rgba_unmultiplied(0xE2, 0xE8, 0xF2, 215);
            p.menu_hover = Color32::from_rgba_unmultiplied(0xE2, 0xE8, 0xF2, 210);
            p.border_strong = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 220);
            p.separator = Color32::from_rgba_unmultiplied(0x50, 0x5C, 0x70, 110);
            p.text = Color32::from_rgb(0x16, 0x1C, 0x2A);
            p.text_dim = Color32::from_rgb(0x48, 0x54, 0x6A);
            p.light = true;
            p
        }
        "dark" => {
            p.panel_acrylic = Color32::from_rgba_unmultiplied(0x10, 0x14, 0x1C, 185);
            p.acrylic = Color32::from_rgba_unmultiplied(0x0D, 0x11, 0x18, 190);
            p.popup = Color32::from_rgba_unmultiplied(0x15, 0x1A, 0x24, 195);
            p.surface = Color32::from_rgba_unmultiplied(0x12, 0x16, 0x20, 185);
            p.elevated = Color32::from_rgba_unmultiplied(0x1E, 0x24, 0x30, 195);
            p.hover = Color32::from_rgba_unmultiplied(0x28, 0x30, 0x3E, 205);
            p.menu_hover = Color32::from_rgba_unmultiplied(0x28, 0x30, 0x3E, 200);
            p.border_strong = Color32::from_rgba_unmultiplied(0xD6, 0xE2, 0xF2, 190);
            p.separator = Color32::from_rgba_unmultiplied(0xD6, 0xE2, 0xF2, 95);
            p.text = Color32::from_rgb(0xF2, 0xF6, 0xFC);
            p.text_dim = Color32::from_rgb(0xBE, 0xC8, 0xDA);
            p.light = false;
            p
        }
        "purple" => {
            p.panel_acrylic = Color32::from_rgba_unmultiplied(0x37, 0x25, 0x61, 170);
            p.acrylic = Color32::from_rgba_unmultiplied(0x31, 0x20, 0x59, 175);
            p.popup = Color32::from_rgba_unmultiplied(0x3F, 0x2B, 0x6B, 180);
            p.surface = Color32::from_rgba_unmultiplied(0x33, 0x22, 0x5B, 170);
            p.elevated = Color32::from_rgba_unmultiplied(0x45, 0x30, 0x74, 185);
            p.hover = Color32::from_rgba_unmultiplied(0x51, 0x3A, 0x82, 195);
            p.menu_hover = Color32::from_rgba_unmultiplied(0x51, 0x3A, 0x82, 190);
            p.border_strong = Color32::from_rgba_unmultiplied(0xD9, 0xC5, 0xFF, 200);
            p.separator = Color32::from_rgba_unmultiplied(0xD9, 0xC5, 0xFF, 100);
            p.text = Color32::from_rgb(0xF3, 0xEE, 0xFD);
            p.text_dim = Color32::from_rgb(0xCE, 0xC2, 0xE8);
            p.light = false;
            p
        }
        "mint" => {
            p.panel_acrylic = Color32::from_rgba_unmultiplied(0xBE, 0xE8, 0xD4, 165);
            p.acrylic = Color32::from_rgba_unmultiplied(0xB8, 0xE4, 0xCF, 170);
            p.popup = Color32::from_rgba_unmultiplied(0xCA, 0xEE, 0xDB, 175);
            p.surface = Color32::from_rgba_unmultiplied(0xB4, 0xE0, 0xCA, 170);
            p.elevated = Color32::from_rgba_unmultiplied(0xD4, 0xF0, 0xE2, 180);
            p.hover = Color32::from_rgba_unmultiplied(0xDE, 0xF4, 0xE8, 190);
            p.menu_hover = Color32::from_rgba_unmultiplied(0xDE, 0xF4, 0xE8, 185);
            p.border_strong = Color32::from_rgba_unmultiplied(0xF0, 0xFF, 0xF7, 215);
            p.separator = Color32::from_rgba_unmultiplied(0x2E, 0x6B, 0x50, 110);
            // Pale mint: dark text stays readable.
            p.text = Color32::from_rgb(0x10, 0x2E, 0x22);
            p.text_dim = Color32::from_rgb(0x2E, 0x54, 0x44);
            p.light = true;
            p
        }
        _ => p,
    }
}

pub fn apply(ctx: &egui::Context) {
    apply_mode(ctx, false);
}

pub fn apply_mode(ctx: &egui::Context, light: bool) {
    apply_palette(ctx, &palette(light));
}

pub fn apply_palette(ctx: &egui::Context, pal: &Palette) {
    let light = pal.light;
    let pal = *pal;
    let mut style = (*ctx.style()).clone();

    style.text_styles = [
        (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(18.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
    ]
    .into();

    // Generous spacing and padding: nothing feels cramped.
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    style.spacing.window_margin = Margin::same(14.0);
    style.spacing.menu_margin = Margin::same(8.0);
    style.spacing.menu_spacing = 4.0;
    style.spacing.interact_size = Vec2::new(38.0, 28.0);
    style.spacing.text_edit_width = 260.0;
    style.spacing.combo_width = 140.0;

    let mut visuals = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    visuals.dark_mode = !light;
    visuals.override_text_color = Some(pal.text);
    visuals.panel_fill = pal.panel;
    visuals.window_fill = pal.popup;
    visuals.window_stroke = Stroke::new(1.0, pal.border);
    visuals.window_rounding = Rounding::same(18.0);
    visuals.window_shadow = window_shadow();
    visuals.menu_rounding = Rounding::same(18.0);
    visuals.popup_shadow = popup_shadow();
    visuals.extreme_bg_color = if light { Color32::from_rgb(0xFF,0xFF,0xFF) } else { Color32::from_rgb(0x0C, 0x0E, 0x14) };
    visuals.faint_bg_color = pal.surface;
    visuals.code_bg_color = pal.elevated;
    visuals.hyperlink_color = ACCENT_CYAN;
    visuals.selection = egui::style::Selection {
        bg_fill: Color32::from_rgba_unmultiplied(0x63, 0xE2, 0xFF, 52),
        stroke: Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x63, 0xE2, 0xFF, 140)),
    };

    let noninteractive = egui::style::WidgetVisuals {
        bg_fill: pal.surface,
        weak_bg_fill: pal.surface,
        bg_stroke: Stroke::new(1.0, pal.border),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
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
        bg_stroke: Stroke::new(1.0, pal.border_strong),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
    };
    let active = egui::style::WidgetVisuals {
        bg_fill: if light { pal.hover } else { ACTIVE },
        weak_bg_fill: if light { pal.hover } else { ACTIVE },
        bg_stroke: Stroke::new(1.0, pal.border_strong),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
    };
    visuals.widgets.noninteractive = noninteractive;
    visuals.widgets.inactive = inactive;
    visuals.widgets.hovered = hovered;
    visuals.widgets.active = active;
    visuals.widgets.open = inactive;

    style.visuals = visuals;
    ctx.set_style(style);
}

pub fn apply_menu_visuals(ui: &mut egui::Ui, pal: &Palette) {
    let mut style: egui::Style = (**ui.style()).clone();
    let mut visuals = style.visuals.clone();

    visuals.dark_mode = !pal.light;
    visuals.override_text_color = Some(pal.text);
    visuals.panel_fill = pal.popup;
    visuals.window_fill = pal.popup;
    visuals.window_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.window_rounding = Rounding::same(18.0);
    visuals.menu_rounding = Rounding::same(18.0);
    visuals.extreme_bg_color = if pal.light { Color32::WHITE } else { Color32::from_rgb(0x0C, 0x0E, 0x14) };
    visuals.faint_bg_color = pal.surface;
    visuals.code_bg_color = pal.elevated;
    visuals.hyperlink_color = if pal.light { ACCENT_BLUE } else { ACCENT_CYAN };
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(0x63, 0xE2, 0xFF, 52);

    let noninteractive = egui::style::WidgetVisuals {
        bg_fill: pal.surface,
        weak_bg_fill: pal.surface,
        bg_stroke: Stroke::new(1.0, pal.border),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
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
        bg_stroke: Stroke::new(1.0, pal.border_strong),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
    };
    let active = egui::style::WidgetVisuals {
        bg_fill: if pal.light { pal.hover } else { ACTIVE },
        weak_bg_fill: if pal.light { pal.hover } else { ACTIVE },
        bg_stroke: Stroke::new(1.0, pal.border_strong),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
    };
    visuals.widgets.noninteractive = noninteractive;
    visuals.widgets.inactive = inactive;
    visuals.widgets.hovered = hovered;
    visuals.widgets.active = active;
    visuals.widgets.open = inactive;

    style.visuals = visuals;
    ui.set_style(style);
}

pub fn menu_frame(pal: &Palette) -> egui::Frame {
    egui::Frame {
        fill: pal.acrylic,
        rounding: Rounding::same(17.0),
        stroke: Stroke::new(1.0, pal.border_strong),
        inner_margin: Margin::symmetric(6.0, 8.0),
        shadow: popup_shadow(),
        ..Default::default()
    }
}

pub fn draw_check(painter: &egui::Painter, pos: Pos2, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    let pts = vec![
        pos + Vec2::new(-4.0, 0.0),
        pos + Vec2::new(-1.0, 3.0),
        pos + Vec2::new(4.0, -3.0),
    ];
    painter.add(egui::Shape::line(pts, stroke));
}

pub fn draw_toggle(painter: &egui::Painter, rect: Rect, on: bool, color: Color32, pal: &Palette) {
    let bg_color = if on { color } else { pal.surface };
    painter.rect_filled(rect, Rounding::same(rect.height() * 0.5), bg_color);
    painter.rect_stroke(rect, Rounding::same(rect.height() * 0.5), Stroke::new(1.0, pal.border_strong));

    let knob_radius = (rect.height() * 0.5) - 3.0;
    let knob_center = if on {
        Pos2::new(rect.right() - knob_radius - 4.0, rect.center().y)
    } else {
        Pos2::new(rect.left() + knob_radius + 4.0, rect.center().y)
    };
    let knob_color = if on { Color32::WHITE } else { pal.text };
    painter.circle_filled(knob_center, knob_radius, knob_color);
}

pub fn draw_globe(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new(1.0, color);
    painter.circle_stroke(center, radius, stroke);

    // Vertical meridian ellipse (sampled points, x scaled 0.45)
    let mut meridian_pts = Vec::new();
    for i in 0..=16 {
        let t = (i as f32 / 16.0) * std::f32::consts::TAU;
        meridian_pts.push(center + Vec2::new(radius * 0.45 * t.cos(), radius * t.sin()));
    }
    painter.add(egui::Shape::line(meridian_pts, stroke));

    // Horizontal equator line
    painter.line_segment([center + Vec2::new(-radius, 0.0), center + Vec2::new(radius, 0.0)], stroke);

    // Two latitude arcs/lines clipped by chord width
    let lat_offset = radius * 0.5;
    let chord_width_top = (radius.powi(2) - lat_offset.powi(2)).sqrt();
    painter.line_segment(
        [center + Vec2::new(-chord_width_top, -lat_offset), center + Vec2::new(chord_width_top, -lat_offset)],
        stroke,
    );
    painter.line_segment(
        [center + Vec2::new(-chord_width_top, lat_offset), center + Vec2::new(chord_width_top, lat_offset)],
        stroke,
    );
}

pub fn draw_lock(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.2, color);
    let body_rect = Rect::from_center_size(center + Vec2::new(0.0, 3.0), Vec2::new(12.0, 10.0));
    painter.rect_stroke(body_rect, Rounding::same(2.0), stroke);
    painter.rect_filled(body_rect, Rounding::same(2.0), color.linear_multiply(0.2));

    // Shackle arc (sampled semicircle) above
    let mut shackle_pts = Vec::new();
    for i in 0..=12 {
        let t = (i as f32 / 12.0) * std::f32::consts::PI;
        shackle_pts.push(center + Vec2::new(-4.0 + 8.0 * t.cos(), -2.0 - 5.0 * t.sin()));
    }
    painter.add(egui::Shape::line(shackle_pts, stroke));
}

pub fn draw_power(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    // Vertical stem line
    painter.line_segment([center + Vec2::new(0.0, -7.0), center + Vec2::new(0.0, 0.0)], stroke);

    // Arc with gap at top (sampled)
    let mut arc_pts = Vec::new();
    for i in 3..=21 {
        let t = (i as f32 / 24.0) * std::f32::consts::TAU;
        arc_pts.push(center + Vec2::new(6.0 * t.cos(), 6.0 * t.sin() + 1.0));
    }
    painter.add(egui::Shape::line(arc_pts, stroke));
}

pub fn draw_restart(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    // ~300 degree arc
    let mut arc_pts = Vec::new();
    for i in 0..=20 {
        let t = (i as f32 / 24.0) * std::f32::consts::TAU * 0.83;
        arc_pts.push(center + Vec2::new(6.0 * t.cos(), 6.0 * t.sin()));
    }
    painter.add(egui::Shape::line(arc_pts, stroke));

    // Arrowhead two segments
    let arrow_tip = center + Vec2::new(6.0, 2.0);
    painter.line_segment([arrow_tip, arrow_tip + Vec2::new(-4.0, -3.0)], stroke);
    painter.line_segment([arrow_tip, arrow_tip + Vec2::new(0.0, -4.0)], stroke);
}

pub fn draw_close_x(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let r = 4.5;
    painter.line_segment([center + Vec2::new(-r, -r), center + Vec2::new(r, r)], stroke);
    painter.line_segment([center + Vec2::new(-r, r), center + Vec2::new(r, -r)], stroke);
}

pub fn menu_separator(ui: &mut egui::Ui, pal: &Palette) {
    let stroke = Stroke::new(1.0, pal.separator);
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 9.0));
    let y = rect.center().y;
    ui.painter().line_segment(
        [Pos2::new(rect.left() + 8.0, y), Pos2::new(rect.right() - 8.0, y)],
        stroke,
    );
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn test_menu_palette_contrast() {
        let pal_light = palette(true);
        let pal_dark = palette(false);
        assert_ne!(pal_light.text, pal_dark.text);
    }

    fn srgb_to_linear(c: u8) -> f32 {
        let v = c as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    fn luminance(c: Color32) -> f32 {
        0.2126 * srgb_to_linear(c.r()) + 0.7152 * srgb_to_linear(c.g()) + 0.0722 * srgb_to_linear(c.b())
    }

    fn contrast_ratio(fg: Color32, bg: Color32) -> f32 {
        let l1 = luminance(fg);
        let l2 = luminance(bg);
        let hi = l1.max(l2);
        let lo = l1.min(l2);
        (hi + 0.05) / (lo + 0.05)
    }

    fn composite(fg: Color32, bg: Color32) -> Color32 {
        let a = fg.a() as f32 / 255.0;
        let inv_a = 1.0 - a;
        Color32::from_rgb(
            (fg.r() as f32 * a + bg.r() as f32 * inv_a) as u8,
            (fg.g() as f32 * a + bg.g() as f32 * inv_a) as u8,
            (fg.b() as f32 * a + bg.b() as f32 * inv_a) as u8,
        )
    }

    #[test]
    fn test_smooth_palette_contrast_and_classic() {
        for &light in &[true, false] {
            let pal = smooth_palette(light);
            assert!(contrast_ratio(pal.text, pal.panel) >= 7.0, "text/panel contrast failed for light={}", light);
            assert!(contrast_ratio(pal.text_dim, pal.panel) >= 4.5, "text_dim/panel contrast failed for light={}", light);
            assert!(contrast_ratio(pal.text, pal.elevated) >= 4.5, "text/elevated contrast failed for light={}", light);
            assert!(contrast_ratio(pal.text, pal.hover) >= 4.5, "text/hover contrast failed for light={}", light);

            let comp_black = composite(pal.panel_acrylic, Color32::BLACK);
            let comp_white = composite(pal.panel_acrylic, Color32::WHITE);
            assert!(contrast_ratio(pal.text, comp_black) >= 7.0, "text vs panel_acrylic over BLACK failed for light={}", light);
            assert!(contrast_ratio(pal.text, comp_white) >= 7.0, "text vs panel_acrylic over WHITE failed for light={}", light);
        }

        // Classic exact palette check
        let cp_light = palette(true);
        assert_eq!(cp_light.panel, Color32::from_rgb(0xF3, 0xF5, 0xFA));
        assert_eq!(cp_light.text, Color32::from_rgb(0x1B, 0x22, 0x30));
        assert_eq!(cp_light.text_dim, Color32::from_rgb(0x5A, 0x65, 0x78));

        let cp_dark = palette(false);
        assert_eq!(cp_dark.panel, Color32::from_rgb(15, 18, 28));
        assert_eq!(cp_dark.text, TEXT);
        assert_eq!(cp_dark.text_dim, TEXT_DIM);

        // Smooth border alpha > classic border alpha and smooth panel_acrylic != classic
        for &light in &[true, false] {
            let sp = smooth_palette(light);
            let cp = palette(light);
            assert!(sp.border.a() > cp.border.a(), "smooth border alpha should exceed classic for light={}", light);
            assert_ne!(sp.panel_acrylic, cp.panel_acrylic);
        }
    }

    #[test]
    fn test_glass_palette() {
        let glasses = ["transparent", "pink", "blue", "white", "dark", "purple", "mint"];
        for &light in &[true, false] {
            let base = smooth_palette(light);
            let default_p = glass_palette(base.clone(), "default");
            assert_eq!(default_p.panel_acrylic, base.panel_acrylic);
            assert_eq!(default_p.text, base.text);
    
            for &g in &glasses {
                let gp = glass_palette(base.clone(), g);
                assert_ne!(gp.panel_acrylic, base.panel_acrylic);
                assert!(gp.panel_acrylic.a() < 245);
                assert!(gp.acrylic.a() < 245);
                assert!(gp.popup.a() < 245);
                assert!(gp.surface.a() < 245);
                assert!(gp.elevated.a() < 245);
            }
    
            let white_gp = glass_palette(base.clone(), "white");
            let white_bg = composite(white_gp.panel_acrylic, Color32::WHITE);
            assert!(luminance(white_gp.text) < 0.1);
            assert!(contrast_ratio(white_gp.text, white_bg) >= 4.5);
    
            let dark_gp = glass_palette(base.clone(), "dark");
            let dark_bg = composite(dark_gp.panel_acrylic, Color32::BLACK);
            assert!(luminance(dark_gp.text) > 0.7);
            assert!(contrast_ratio(dark_gp.text, dark_bg) >= 4.5);
    
            let pink_gp = glass_palette(base.clone(), "pink");
            assert!(luminance(pink_gp.text) < 0.1);
    
            let mint_gp = glass_palette(base.clone(), "mint");
            assert!(luminance(mint_gp.text) < 0.1);
    
            let blue_gp = glass_palette(base.clone(), "blue");
            assert!(luminance(blue_gp.text) > 0.7);
    
            let purple_gp = glass_palette(base.clone(), "purple");
            assert!(luminance(purple_gp.text) > 0.7);
    
            let trans_gp = glass_palette(base.clone(), "transparent");
            assert_eq!(trans_gp.text, base.text);
            assert_eq!(trans_gp.text_dim, base.text_dim);
            assert_eq!(trans_gp.light, base.light);
        }
    }
}
