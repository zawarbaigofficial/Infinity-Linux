// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! infinity-lock — Wayland session lock screen for Infinity OS.
//!
//! Uses the `ext-session-lock-v1` protocol (labwc 0.9 implements it) so the
//! lock surface is drawn above every window and normal clients get no input
//! while locked. The screen shows the current wallpaper with a dark overlay,
//! a live clock and date, the account name of the real uid, a masked password
//! field with an animated sign-in button, power menu (Sleep, Lock, Restart,
//! Shut down), and smooth success transition.
//!
//! Authentication goes through PAM (service `login`) loaded at run time with
//! `dlopen("libpam.so.0")`. It fails closed: an empty password, a PAM error,
//! or a missing PAM library never unlocks the screen. The password is never
//! logged or printed. Accounts without a usable password (the live image
//! user has none) are told about it and the lock is not started, so the user
//! is never trapped on a lock screen they cannot open.

use std::collections::HashMap;
use std::fs;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::raw::{c_char, c_int, c_void};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use tiny_skia::{Paint, Pixmap, Rect as SkRect, Transform};

use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};

use infinity_desktop::icons;
use infinity_desktop::system::{self, DesktopPrefs};

// ---------------------------------------------------------------------------
// PAM (loaded at run time, no build-time libpam headers needed)
// ---------------------------------------------------------------------------

mod pam {
    use super::{c_char, c_int, c_void};
    use std::ffi::CString;

    #[repr(C)]
    struct PamMessage {
        msg_style: c_int,
        msg: *const c_char,
    }

    #[repr(C)]
    struct PamResponse {
        resp: *mut c_char,
        resp_retcode: c_int,
    }

    #[repr(C)]
    struct PamConv {
        conv: Option<
            extern "C" fn(
                c_int,
                *mut *const PamMessage,
                *mut *mut PamResponse,
                *mut c_void,
            ) -> c_int,
        >,
        appdata_ptr: *mut c_void,
    }

    type StartFn =
        extern "C" fn(*const c_char, *const c_char, *const PamConv, *mut *mut c_void) -> c_int;
    type AuthFn = extern "C" fn(*mut c_void, c_int) -> c_int;
    type EndFn = extern "C" fn(*mut c_void, c_int) -> c_int;

    const PAM_SUCCESS: c_int = 0;
    const PAM_PROMPT_ECHO_OFF: c_int = 1;
    const PAM_PERM_DENIED: c_int = 6;
    const PAM_AUTH_ERR: c_int = 7;
    const PAM_CRED_INSUFFICIENT: c_int = 8;
    const PAM_AUTHINFO_UNAVAIL: c_int = 9;
    const PAM_USER_UNKNOWN: c_int = 10;
    const PAM_MAXTRIES: c_int = 11;
    const PAM_CONV_ERR: c_int = 19;

    /// PAM conversation: answer password prompts with the password from
    /// `appdata_ptr`; return empty replies for info/error messages.
    extern "C" fn converse(
        num_msg: c_int,
        msg: *mut *const PamMessage,
        resp: *mut *mut PamResponse,
        appdata: *mut c_void,
    ) -> c_int {
        if num_msg <= 0 || msg.is_null() || resp.is_null() || appdata.is_null() {
            return PAM_CONV_ERR;
        }
        let n = num_msg as usize;
        if n > 64 {
            return PAM_CONV_ERR;
        }
        unsafe {
            let ptr = libc::calloc(n, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
            if ptr.is_null() {
                return PAM_CONV_ERR;
            }
            let password = *(appdata as *const *const c_char);
            for i in 0..n {
                let m = *msg.add(i);
                let style = if m.is_null() { 0 } else { (*m).msg_style };
                let reply = if style == PAM_PROMPT_ECHO_OFF {
                    password
                } else {
                    std::ptr::null()
                };
                let copy = if reply.is_null() {
                    std::ptr::null_mut()
                } else {
                    libc::strdup(reply)
                };
                if !reply.is_null() && copy.is_null() {
                    return PAM_CONV_ERR;
                }
                (*ptr.add(i)).resp = copy;
                (*ptr.add(i)).resp_retcode = 0;
            }
            *resp = ptr;
            PAM_SUCCESS
        }
    }

    /// Authenticate `user` with `password` through PAM service `login`.
    /// `Ok(true)` only when PAM accepted both the password and the account.
    pub fn authenticate(user: &str, password: &str) -> Result<bool, String> {
        if password.is_empty() {
            return Ok(false);
        }
        let Ok(pass_c) = CString::new(password) else {
            return Ok(false);
        };
        let Ok(user_c) = CString::new(user) else {
            return Ok(false);
        };
        unsafe {
            let lib = libc::dlopen(
                b"libpam.so.0\0".as_ptr() as *const c_char,
                libc::RTLD_NOW | libc::RTLD_LOCAL,
            );
            if lib.is_null() {
                return Err("PAM (libpam.so.0) is not installed".to_string());
            }
            let sym = |name: &[u8]| -> *mut c_void {
                libc::dlsym(lib, name.as_ptr() as *const c_char)
            };
            let start_p = sym(b"pam_start\0");
            let auth_p = sym(b"pam_authenticate\0");
            let acct_p = sym(b"pam_acct_mgmt\0");
            let end_p = sym(b"pam_end\0");
            if start_p.is_null() || auth_p.is_null() || acct_p.is_null() || end_p.is_null() {
                libc::dlclose(lib);
                return Err("PAM library is incomplete".to_string());
            }
            let start: StartFn = std::mem::transmute(start_p);
            let auth: AuthFn = std::mem::transmute(auth_p);
            let acct: AuthFn = std::mem::transmute(acct_p);
            let end: EndFn = std::mem::transmute(end_p);

            let mut appdata = pass_c.as_ptr() as *mut c_void;
            let conv = PamConv {
                conv: Some(converse),
                appdata_ptr: &mut appdata as *mut *mut c_void as *mut c_void,
            };
            let mut handle: *mut c_void = std::ptr::null_mut();
            let service = b"login\0".as_ptr() as *const c_char;
            let rc = start(service, user_c.as_ptr(), &conv, &mut handle);
            if rc != PAM_SUCCESS || handle.is_null() {
                libc::dlclose(lib);
                return Err(format!("PAM could not start (code {rc})"));
            }
            let auth_rc = auth(handle, 0);
            let result = if auth_rc == PAM_SUCCESS {
                let acct_rc = acct(handle, 0);
                Ok(acct_rc == PAM_SUCCESS)
            } else if matches!(
                auth_rc,
                PAM_AUTH_ERR
                    | PAM_CRED_INSUFFICIENT
                    | PAM_AUTHINFO_UNAVAIL
                    | PAM_USER_UNKNOWN
                    | PAM_MAXTRIES
                    | PAM_PERM_DENIED
            ) {
                Ok(false)
            } else {
                Err(format!("PAM authentication error (code {auth_rc})"))
            };
            end(handle, auth_rc);
            libc::dlclose(lib);
            result
        }
    }
}

// ---------------------------------------------------------------------------
// Account lookup
// ---------------------------------------------------------------------------

/// Resolve the real uid (not `$USER`) to its account name and home folder.
fn account_for_uid(uid: u32) -> Option<(String, String)> {
    let text = fs::read_to_string("/etc/passwd").ok()?;
    for line in text.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() >= 7 && parts[2].parse::<u32>().ok() == Some(uid) {
            return Some((parts[0].to_string(), parts[5].to_string()));
        }
    }
    None
}

/// `passwd -S` status field of the account: "P" (usable password), "NP" (no
/// password), "L"/"LK" (locked). Returns None when it cannot be read.
fn password_status(user: &str) -> Option<String> {
    let out = Command::new("passwd")
        .args(["-S", user])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    text.split_whitespace().nth(1).map(|s| s.to_string())
}

fn toast(msg: &str) {
    let _ = Command::new("infinity-panel")
        .arg("--toast")
        .arg(msg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn log(msg: &str) {
    infinity_desktop::log(&format!("infinity-lock: {msg}"));
}

/// True only for the live ISO session: initramfs-init.sh mounts the squashfs
/// lower layer at /mnt/live-ro and runs an overlay root. The disk installer
/// excludes /mnt from its copy, so an installed system has a normal root
/// filesystem and no /mnt/live-ro.
fn is_live_boot() -> bool {
    let root_is_overlay = fs::read_to_string("/proc/mounts")
        .map(|text| {
            text.lines().any(|line| {
                let mut parts = line.split_whitespace();
                let _dev = parts.next();
                parts.next() == Some("/") && parts.next() == Some("overlay")
            })
        })
        .unwrap_or(false);
    root_is_overlay
        && std::path::Path::new("/mnt/live-ro/usr/bin/infinity-session").exists()
}

/// Shared rectangle of the "Enter Desktop" button on the live gate.
fn enter_button_rect(w: u32, h: u32) -> (f32, f32, f32, f32) {
    let wf = w as f32;
    let hf = h as f32;
    let bw = (wf * 0.22).clamp(180.0, 260.0);
    let bh = (hf * 0.064).clamp(40.0, 52.0);
    (((wf - bw) / 2.0).round(), (hf * 0.55).round(), bw, bh)
}

// ---------------------------------------------------------------------------
// Drawing (tiny-skia shapes + ab_glyph text)
// ---------------------------------------------------------------------------

fn load_font(paths: &[&str]) -> Option<FontArc> {
    for path in paths {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}

fn measure_text(font: &FontArc, text: &str, size: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    text.chars()
        .map(|c| scaled.h_advance(scaled.glyph_id(c)))
        .sum()
}

/// Draw one line of text with its baseline at `baseline`, starting at `x`.
fn draw_text(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    size: f32,
    x: f32,
    baseline: f32,
    color: [u8; 3],
    alpha: f32,
) -> f32 {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let stride = pixmap.width();
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let mut pen = x;
    let mut prev = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            pen += scaled.kern(p, gid);
        }
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(pen, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let b = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = b.min.x as i32 + gx as i32;
                let py = b.min.y as i32 + gy as i32;
                if px < 0 || py < 0 || px >= pw || py >= ph {
                    return;
                }
                let a = (cov.clamp(0.0, 1.0) * alpha).clamp(0.0, 1.0);
                if a <= 0.0 {
                    return;
                }
                let data = pixmap.data_mut();
                let idx = ((py as u32 * stride + px as u32) * 4) as usize;
                for i in 0..3 {
                    let old = data[idx + i] as f32;
                    data[idx + i] = (old * (1.0 - a) + color[i] as f32 * a).round() as u8;
                }
                data[idx + 3] = 255;
            });
        }
        pen += scaled.h_advance(gid);
        prev = Some(gid);
    }
    pen - x
}

fn draw_text_centered(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    size: f32,
    cx: f32,
    baseline: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let width = measure_text(font, text, size);
    draw_text(pixmap, font, text, size, cx - width / 2.0, baseline, color, alpha);
}

#[allow(dead_code)]
fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, rgba: [u8; 4]) {
    if let Some(rect) = SkRect::from_xywh(x, y, w, h) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
        pixmap.as_mut().fill_rect(
            rect,
            &paint,
            Transform::identity(),
            None,
        );
    }
}

#[allow(dead_code)]
fn stroke_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, t: f32, rgba: [u8; 4]) {
    fill_rect(pixmap, x, y, w, t, rgba);
    fill_rect(pixmap, x, y + h - t, w, t, rgba);
    fill_rect(pixmap, x, y + t, t, h - 2.0 * t, rgba);
    fill_rect(pixmap, x + w - t, y + t, t, h - 2.0 * t, rgba);
}

/// Build the full-screen background (RGBA, opaque): the current wallpaper
/// cover-cropped and darkened for text contrast, or a solid dark gradient
/// when no wallpaper picture is available.
use image::imageops::{FilterType, crop, resize};

fn fill_rounded_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: [u8; 4]) {
    let mut path = tiny_skia::PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + h - r);
    path.line_to(x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
    let path = path.finish().unwrap();
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
}

fn stroke_rounded_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, t: f32, rgba: [u8; 4]) {
    let mut path = tiny_skia::PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + h - r);
    path.line_to(x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
    let path = path.finish().unwrap();
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    paint.anti_alias = true;
    let stroke = tiny_skia::Stroke { width: t, ..Default::default() };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn fill_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let x0 = (cx - r).floor() as i32;
    let x1 = (cx + r).ceil() as i32;
    let y0 = (cy - r).floor() as i32;
    let y1 = (cy + r).ceil() as i32;
    let data = pixmap.data_mut();
    for y in y0..=y1 {
        if y < 0 || y >= ph { continue; }
        let dy = (y as f32 - cy).powi(2);
        for x in x0..=x1 {
            if x < 0 || x >= pw { continue; }
            let dx = (x as f32 - cx).powi(2);
            let dist = (dx + dy).sqrt();
            if dist <= r {
                let coverage = ((r + 0.5 - dist) / 1.0).clamp(0.0, 1.0);
                let idx = ((y * pw + x) * 4) as usize;
                if idx + 3 < data.len() {
                    let a = (rgba[3] as f32 * coverage / 255.0).clamp(0.0, 1.0);
                    let src_a = a;
                    let dst_a = data[idx + 3] as f32 / 255.0;
                    let out_a = src_a + dst_a * (1.0 - src_a);
                    let out_r = (rgba[0] as f32 * src_a + data[idx] as f32 * (1.0 - src_a)).clamp(0.0, 255.0);
                    let out_g = (rgba[1] as f32 * src_a + data[idx + 1] as f32 * (1.0 - src_a)).clamp(0.0, 255.0);
                    let out_b = (rgba[2] as f32 * src_a + data[idx + 2] as f32 * (1.0 - src_a)).clamp(0.0, 255.0);
                    data[idx] = out_r as u8;
                    data[idx + 1] = out_g as u8;
                    data[idx + 2] = out_b as u8;
                    data[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn stroke_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, t: f32, rgba: [u8; 4]) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let r_outer = r + t / 2.0;
    let r_inner = (r - t / 2.0).max(0.0);
    let x0 = (cx - r_outer).floor() as i32;
    let x1 = (cx + r_outer).ceil() as i32;
    let y0 = (cy - r_outer).floor() as i32;
    let y1 = (cy + r_outer).ceil() as i32;
    let data = pixmap.data_mut();
    for y in y0..=y1 {
        if y < 0 || y >= ph { continue; }
        let dy = (y as f32 - cy).powi(2);
        for x in x0..=x1 {
            if x < 0 || x >= pw { continue; }
            let dx = (x as f32 - cx).powi(2);
            let dist = (dx + dy).sqrt();
            if dist >= r_inner && dist <= r_outer {
                let coverage = ((t / 2.0 + 0.5 - (dist - r).abs()) / 1.0).clamp(0.0, 1.0);
                let idx = ((y * pw + x) * 4) as usize;
                if idx + 3 < data.len() {
                    let a = (rgba[3] as f32 * coverage / 255.0).clamp(0.0, 1.0);
                    let src_a = a;
                    let dst_a = data[idx + 3] as f32 / 255.0;
                    let out_a = src_a + dst_a * (1.0 - src_a);
                    let out_r = (rgba[0] as f32 * src_a + data[idx] as f32 * (1.0 - src_a)).clamp(0.0, 255.0);
                    let out_g = (rgba[1] as f32 * src_a + data[idx + 1] as f32 * (1.0 - src_a)).clamp(0.0, 255.0);
                    let out_b = (rgba[2] as f32 * src_a + data[idx + 2] as f32 * (1.0 - src_a)).clamp(0.0, 255.0);
                    data[idx] = out_r as u8;
                    data[idx + 1] = out_g as u8;
                    data[idx + 2] = out_b as u8;
                    data[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn draw_line(pixmap: &mut Pixmap, x1: f32, y1: f32, x2: f32, y2: f32, t: f32, rgba: [u8; 4]) {
    let mut path = tiny_skia::PathBuilder::new();
    path.move_to(x1, y1);
    path.line_to(x2, y2);
    let path = path.finish().unwrap();
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    paint.anti_alias = true;
    let stroke = tiny_skia::Stroke {
        width: t,
        line_cap: tiny_skia::LineCap::Round,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

struct LoginLayout {
    pub card: (f32, f32, f32, f32),
    pub avatar: (f32, f32, f32),
    pub user_baseline: f32,
    pub pw_box: (f32, f32, f32, f32),
    pub eye: (f32, f32, f32, f32),
    pub submit: (f32, f32, f32, f32),
    pub power: (f32, f32, f32),
    pub power_menu: (f32, f32, f32, f32),
    pub sleep_row: (f32, f32, f32, f32),
    pub lock_row: (f32, f32, f32, f32),
    pub restart_row: (f32, f32, f32, f32),
    pub shutdown_row: (f32, f32, f32, f32),
}

fn login_layout(w: u32, h: u32, shake_dx: f32) -> LoginLayout {
    let wf = w as f32;
    let hf = h as f32;
    let cx = wf / 2.0 + shake_dx;
    let avatar_r = (hf * 0.055).clamp(34.0, 56.0);
    let avatar_cy = hf * 0.40;
    let user_baseline = avatar_cy + avatar_r + 36.0;
    let box_w = (wf * 0.36).clamp(280.0, 440.0);
    let box_h = (hf * 0.072).clamp(46.0, 58.0);
    let box_x = cx - box_w / 2.0;
    let box_y = user_baseline + 18.0;
    let eye = (box_x + box_w - 42.0, box_y + 6.0, 36.0, box_h - 12.0);
    let submit_h = (hf * 0.065).clamp(44.0, 52.0);
    let submit = (box_x, box_y + box_h + 12.0, box_w, submit_h);
    let card_w = (box_w + 96.0).min(wf * 0.94);
    let card = (
        cx - card_w / 2.0,
        avatar_cy - avatar_r - 24.0,
        card_w,
        (submit.1 + submit.3 + 54.0) - (avatar_cy - avatar_r - 24.0),
    );
    let power = (wf - 46.0, hf - 46.0, 22.0);
    let menu_w = 210.0;
    let menu_h = 192.0;
    let menu_x = (wf - 226.0).clamp(10.0, (wf - menu_w - 10.0).max(10.0));
    let menu_y = (hf - 250.0).clamp(10.0, (hf - menu_h - 10.0).max(10.0));
    let power_menu = (menu_x, menu_y, menu_w, menu_h);
    let row_w = menu_w - 16.0;
    let row_h = 42.0;
    let sleep_row = (menu_x + 8.0, menu_y + 8.0, row_w, row_h);
    let lock_row = (menu_x + 8.0, menu_y + 52.0, row_w, row_h);
    let restart_row = (menu_x + 8.0, menu_y + 96.0, row_w, row_h);
    let shutdown_row = (menu_x + 8.0, menu_y + 140.0, row_w, row_h);
    LoginLayout {
        card,
        avatar: (cx, avatar_cy, avatar_r),
        user_baseline,
        pw_box: (box_x, box_y, box_w, box_h),
        eye,
        submit,
        power,
        power_menu,
        sleep_row,
        lock_row,
        restart_row,
        shutdown_row,
    }
}

fn lock_light() -> bool {
    match system::setting_value("theme_login").as_deref() {
        Some("light") => true,
        Some("dark") => false,
        _ => system::setting_value("theme_mode").as_deref() == Some("light"),
    }
}

fn make_background(w: u32, h: u32, wallpaper: Option<&str>, light: bool) -> Vec<u8> {
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut painted = false;
    if let Some(path) = wallpaper {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(img) = image::load_from_memory(&bytes) {
                let rgba = img.to_rgba8();
                let (iw, ih) = rgba.dimensions();
                if iw > 0 && ih > 0 {
                    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
                    let nw = (iw as f32 * scale).ceil() as u32;
                    let nh = (ih as f32 * scale).ceil() as u32;
                    let resized = resize(&rgba, nw, nh, FilterType::Triangle);
                    let ox = (nw - w) / 2;
                    let oy = (nh - h) / 2;
                    let mut resized = resized;
                    let cropped = crop(&mut resized, ox, oy, w, h).to_image();
                    let blur_w = nw.max(1) / 14;
                    let blur_h = nh.max(1) / 14;
                    let small = resize(&cropped, blur_w, blur_h, FilterType::Triangle);
                    let blurred = resize(&small, w, h, FilterType::Triangle);
                    let (tint_r, tint_g, tint_b, pic_pct, tint_pct) = if light {
                        (238, 242, 248, 45, 55)
                    } else {
                        (10, 12, 18, 40, 60)
                    };
                    for y in 0..h {
                        for x in 0..w {
                            let p = blurred.get_pixel(x, y);
                            let idx = ((y * w + x) * 4) as usize;
                            out[idx] = ((p[0] as u32 * pic_pct + tint_r as u32 * tint_pct) / 100) as u8;
                            out[idx + 1] = ((p[1] as u32 * pic_pct + tint_g as u32 * tint_pct) / 100) as u8;
                            out[idx + 2] = ((p[2] as u32 * pic_pct + tint_b as u32 * tint_pct) / 100) as u8;
                            out[idx + 3] = 255;
                        }
                    }
                    painted = true;
                }
            }
        }
    }
    if !painted {
        let (r0, g0, b0, r1, g1, b1) = if light {
            (232, 238, 248, 205, 216, 235)
        } else {
            (16, 19, 29, 9, 11, 17)
        };
        for y in 0..h {
            let t = y as f32 / h.max(1) as f32;
            let r = ((r0 as f32) * (1.0 - t) + (r1 as f32) * t) as u8;
            let g = ((g0 as f32) * (1.0 - t) + (g1 as f32) * t) as u8;
            let b = ((b0 as f32) * (1.0 - t) + (b1 as f32) * t) as u8;
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                out[idx] = r;
                out[idx + 1] = g;
                out[idx + 2] = b;
                out[idx + 3] = 255;
            }
        }
    }
    out
}

struct Look {
    username: String,
    password_len: usize,
    error: Option<String>,
    notice: Option<String>,
    busy: bool,
    clock: String,
    date: String,
    accent: [u8; 3],
    wallpaper: Option<String>,
    login_mode: bool,
    live_bypass: bool,
    light: bool,
    show_password: bool,
    password_text: String,
    shake_dx: f32,
    power_open: bool,
    power_sel: Option<usize>,
    pointer: (f64, f64),
    success_t: f32,
    press_t: f32,
    caret_on: bool,
    anim_ms: u32,
}

fn render_surface(
    width: u32,
    height: u32,
    bg: &mut Option<Vec<u8>>,
    look: &Look,
    fonts: &(Option<FontArc>, Option<FontArc>),
) -> Option<Vec<u8>> {
    let w = width;
    let h = height;
    if w < 16 || h < 16 {
        return None;
    }
    if bg.is_none() {
        *bg = Some(make_background(w, h, look.wallpaper.as_deref(), look.light));
    }
    let mut pixmap = Pixmap::new(w, h)?;
    pixmap.data_mut().copy_from_slice(bg.as_ref()?);

    let wf = w as f32;
    let hf = h as f32;
    let cx = wf / 2.0;
    let (font_reg, font_bold) = fonts;

    let (text, dim, faint, card_rgba, card_border, field_rgba, error_col) = if look.light {
        ([27, 34, 48], [90, 101, 120], [110, 120, 138], [255, 255, 255, 178], [255, 255, 255, 160], [255, 255, 255, 235], [220, 60, 60, 255])
    } else {
        ([230, 236, 245], [186, 196, 214], [154, 164, 184], [16, 20, 32, 178], [255, 255, 255, 36], [18, 22, 34, 232], [248, 113, 113, 255])
    };

    let dy = -70.0 * look.success_t;
    let layout = login_layout(w, h, look.shake_dx);

    // Clock and date prominence
    let clock_size = (hf * 0.16).clamp(44.0, 140.0);
    let date_size = (hf * 0.036).clamp(16.0, 30.0);
    let clock_baseline = hf * 0.175 + dy;

    if !look.light {
        // Soft shadow for clock in dark theme
        if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
            draw_text_centered(&mut pixmap, font, &look.clock, clock_size, cx + 2.0, clock_baseline + 2.0, [0, 0, 0], 0.4);
        }
    }
    if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
        draw_text_centered(&mut pixmap, font, &look.clock, clock_size, cx, clock_baseline, text, 1.0);
    }

    // Date pill
    if let Some(font) = font_reg {
        let date_w = measure_text(font, &look.date, date_size);
        let pill_w = date_w + 32.0;
        let pill_h = date_size + 12.0;
        let pill_x = cx - pill_w / 2.0;
        let pill_y = clock_baseline + clock_size * 0.35 + 10.0;
        fill_rounded_rect(&mut pixmap, pill_x, pill_y, pill_w, pill_h, pill_h / 2.0, card_rgba);
        stroke_rounded_rect(&mut pixmap, pill_x, pill_y, pill_w, pill_h, pill_h / 2.0, 1.0, card_border);
        draw_text_centered(&mut pixmap, font, &look.date, date_size, cx, pill_y + pill_h / 2.0 + date_size * 0.35, dim, 1.0);
    }

    // Card
    let raw_card = if look.live_bypass {
        let (_, by, _, bh) = enter_button_rect(w, h);
        (layout.card.0, layout.card.1, layout.card.2, (by + bh + 64.0 - layout.card.1).max(layout.card.3))
    } else {
        layout.card
    };
    let card = (raw_card.0, raw_card.1 + dy, raw_card.2, raw_card.3);

    // Soft shadow for card
    fill_rounded_rect(&mut pixmap, card.0, card.1 + 10.0, card.2, card.3, 18.0, [0, 0, 0, 60]);
    // Card
    fill_rounded_rect(&mut pixmap, card.0, card.1, card.2, card.3, 18.0, card_rgba);
    stroke_rounded_rect(&mut pixmap, card.0, card.1, card.2, card.3, 18.0, 1.0, card_border);

    // Avatar
    let accent = look.accent;
    let avatar_cy = layout.avatar.1 + dy;
    let avatar_light = [(accent[0] as f32 * 0.75 + 255.0 * 0.25) as u8, (accent[1] as f32 * 0.75 + 255.0 * 0.25) as u8, (accent[2] as f32 * 0.75 + 255.0 * 0.25) as u8];
    fill_circle(&mut pixmap, layout.avatar.0, avatar_cy, layout.avatar.2, [accent[0], accent[1], accent[2], 255]);
    fill_circle(&mut pixmap, layout.avatar.0, avatar_cy, layout.avatar.2 * 0.86, [avatar_light[0], avatar_light[1], avatar_light[2], 255]);
    if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
        let initial = look.username.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
        let size = layout.avatar.2 * 0.95;
        draw_text_centered(&mut pixmap, font, &initial, size, layout.avatar.0, avatar_cy + size * 0.35, [255, 255, 255], 1.0);
    }

    if look.live_bypass {
        let title_size = (hf * 0.045).clamp(24.0, 38.0);
        let user_y = layout.user_baseline + dy;
        if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
            draw_text_centered(&mut pixmap, font, "Welcome to Infinity OS", title_size, cx, user_y, text, 1.0);
        }
        if let Some(font) = font_reg {
            draw_text_centered(&mut pixmap, font, &format!("Live session — {}", look.username), (hf * 0.030).clamp(14.0, 22.0), cx, user_y + title_size * 1.2, dim, 1.0);
        }

        let (bx, by_raw, bw, bh) = enter_button_rect(w, h);
        let by = by_raw + dy;
        let press_shrink = look.press_t * 3.0;
        let btn_rect = (bx + look.shake_dx + press_shrink, by + press_shrink, bw - press_shrink * 2.0, bh - press_shrink * 2.0);

        let hover = (look.pointer.0 as f32) >= bx && (look.pointer.0 as f32) < bx + bw && (look.pointer.1 as f32) >= by && (look.pointer.1 as f32) < by + bh;
        let fill_col = if hover {
            [accent[0].saturating_add(25), accent[1].saturating_add(25), accent[2].saturating_add(25), 255]
        } else {
            [accent[0], accent[1], accent[2], 255]
        };

        if hover {
            stroke_rounded_rect(&mut pixmap, bx + look.shake_dx - 2.0, by - 2.0, bw + 4.0, bh + 4.0, 10.0, 1.0, [accent[0], accent[1], accent[2], 220]);
        }
        fill_rounded_rect(&mut pixmap, btn_rect.0, btn_rect.1, btn_rect.2, btn_rect.3, (8.0 - press_shrink).max(4.0), fill_col);

        let btn_size = (hf * 0.030).clamp(15.0, 21.0);
        if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
            let label = "Enter Desktop";
            let tw = measure_text(font, label, btn_size);
            let text_cx = btn_rect.0 + btn_rect.2 / 2.0 - 10.0;
            draw_text_centered(&mut pixmap, font, label, btn_size, text_cx, btn_rect.1 + btn_rect.3 / 2.0 + btn_size * 0.35, [10, 12, 18], 1.0);
            // Drawn right-arrow after text
            let arrow_x = text_cx + tw / 2.0 + 12.0;
            let arrow_y = btn_rect.1 + btn_rect.3 / 2.0;
            draw_line(&mut pixmap, arrow_x - 6.0, arrow_y, arrow_x + 6.0, arrow_y, 2.0, [10, 12, 18, 255]);
            draw_line(&mut pixmap, arrow_x + 6.0, arrow_y, arrow_x + 1.0, arrow_y - 4.0, 2.0, [10, 12, 18, 255]);
            draw_line(&mut pixmap, arrow_x + 6.0, arrow_y, arrow_x + 1.0, arrow_y + 4.0, 2.0, [10, 12, 18, 255]);
        }

        if let Some(font) = font_reg {
            let hint = if look.success_t > 0.0 {
                "Welcome to your desktop"
            } else {
                "Live session — no password needed. Press Enter or click Enter Desktop."
            };
            draw_text_centered(&mut pixmap, font, hint, 12.0, cx, by + bh + 30.0, faint, 1.0);
        }
        if let Some(err) = look.error.as_deref() {
            if let Some(font) = font_reg {
                draw_text_centered(&mut pixmap, font, err, 13.0, cx, by + bh + 54.0, [error_col[0], error_col[1], error_col[2]], 1.0);
            }
        } else if let Some(not) = look.notice.as_deref() {
            if let Some(font) = font_reg {
                draw_text_centered(&mut pixmap, font, not, 13.0, cx, by + bh + 54.0, [accent[0], accent[1], accent[2]], 1.0);
            }
        }
    } else {
        if let Some(font) = font_reg {
            let user_size = (hf * 0.030).clamp(16.0, 24.0);
            draw_text_centered(&mut pixmap, font, &look.username, user_size, cx + look.shake_dx, layout.user_baseline + dy, text, 1.0);
        }

        // Password field
        let pw_y = layout.pw_box.1 + dy;
        let border_color = if look.error.is_some() {
            error_col
        } else if look.busy {
            [faint[0], faint[1], faint[2], 255]
        } else {
            [look.accent[0], look.accent[1], look.accent[2], 255]
        };
        let border_thickness = if look.error.is_some() { 2.0 } else { 1.5 };
        fill_rounded_rect(&mut pixmap, layout.pw_box.0, pw_y, layout.pw_box.2, layout.pw_box.3, 8.0, field_rgba);
        stroke_rounded_rect(&mut pixmap, layout.pw_box.0, pw_y, layout.pw_box.2, layout.pw_box.3, 8.0, border_thickness, border_color);

        let input_size = (hf * 0.028).clamp(14.0, 20.0);
        let input_baseline = pw_y + layout.pw_box.3 / 2.0 + input_size * 0.35;
        let mut drawn_text_w = 0.0;
        if let Some(font) = font_reg {
            let max_width = (layout.eye.0 - layout.pw_box.0 - 24.0).max(100.0);
            let content = if look.password_len == 0 {
                "Password".to_string()
            } else if look.show_password {
                let text = &look.password_text;
                let start = text.len().saturating_sub(28);
                text[start..].to_string()
            } else {
                "•".repeat(look.password_len.min(28))
            };
            let color = if look.password_len == 0 { faint } else { text };
            let mut measured = measure_text(font, &content, input_size);
            let mut truncated = content;
            while measured > max_width && !truncated.is_empty() {
                truncated.remove(0);
                measured = measure_text(font, &truncated, input_size);
            }
            draw_text(&mut pixmap, font, &truncated, input_size, layout.pw_box.0 + 16.0, input_baseline, color, 1.0);
            drawn_text_w = measured;
        }

        // Caret line (only when password non-empty)
        if look.password_len > 0 && look.caret_on && !look.busy {
            let caret_x = layout.pw_box.0 + 16.0 + drawn_text_w + 2.0;
            let caret_y1 = pw_y + 10.0;
            let caret_y2 = pw_y + layout.pw_box.3 - 10.0;
            draw_line(&mut pixmap, caret_x, caret_y1, caret_x, caret_y2, 1.8, [look.accent[0], look.accent[1], look.accent[2], 255]);
        }

        // Eye button inside password box right end
        let eye_y = layout.eye.1 + dy;
        let eye_hover = layout.eye.0 <= look.pointer.0 as f32 && (look.pointer.0 as f32) < layout.eye.0 + layout.eye.2 &&
                        eye_y <= look.pointer.1 as f32 && (look.pointer.1 as f32) < eye_y + layout.eye.3;
        if eye_hover {
            fill_rounded_rect(&mut pixmap, layout.eye.0, eye_y, layout.eye.2, layout.eye.3, 6.0, [faint[0], faint[1], faint[2], 60]);
        }
        let eye_cx = layout.eye.0 + layout.eye.2 / 2.0;
        let eye_cy = eye_y + layout.eye.3 / 2.0;
        stroke_circle(&mut pixmap, eye_cx, eye_cy, 7.0, 1.8, [dim[0], dim[1], dim[2], 255]);
        fill_circle(&mut pixmap, eye_cx, eye_cy, 2.8, [dim[0], dim[1], dim[2], 255]);
        if !look.show_password {
            draw_line(&mut pixmap, eye_cx - 6.0, eye_cy - 6.0, eye_cx + 6.0, eye_cy + 6.0, 1.8, [dim[0], dim[1], dim[2], 255]);
        }

        // Prominent Sign in / Unlock submit button (under password box)
        let sub_x = layout.submit.0;
        let sub_y = layout.submit.1 + dy;
        let sub_w = layout.submit.2;
        let sub_h = layout.submit.3;

        let press_shrink = look.press_t * 3.0;
        let submit_rect = (sub_x + press_shrink, sub_y + press_shrink, sub_w - press_shrink * 2.0, sub_h - press_shrink * 2.0);

        let sub_hover = (look.pointer.0 as f32) >= sub_x && (look.pointer.0 as f32) < sub_x + sub_w &&
                        (look.pointer.1 as f32) >= sub_y && (look.pointer.1 as f32) < sub_y + sub_h;

        if sub_hover {
            stroke_rounded_rect(&mut pixmap, sub_x - 2.0, sub_y - 2.0, sub_w + 4.0, sub_h + 4.0, 12.0, 1.0, [accent[0], accent[1], accent[2], 220]);
        }

        let fill_col = if look.busy {
            [accent[0], accent[1], accent[2], 150]
        } else if sub_hover {
            [accent[0].saturating_add(25), accent[1].saturating_add(25), accent[2].saturating_add(25), 255]
        } else {
            [accent[0], accent[1], accent[2], 255]
        };
        fill_rounded_rect(&mut pixmap, submit_rect.0, submit_rect.1, submit_rect.2, submit_rect.3, (10.0 - press_shrink).max(4.0), fill_col);

        let label_color = if look.light { [10, 12, 18] } else { [255, 255, 255] };
        if look.busy {
            if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
                draw_text_centered(&mut pixmap, font, "Checking...", 15.0, submit_rect.0 + submit_rect.2 / 2.0 - 12.0, submit_rect.1 + submit_rect.3 / 2.0 + 5.0, label_color, 1.0);
            }
            // Rotating arc spinner
            let spin_center_x = submit_rect.0 + submit_rect.2 - 24.0;
            let spin_center_y = submit_rect.1 + submit_rect.3 / 2.0;
            let spin_angle = (look.anim_ms as f32 * 0.5) % 360.0;
            for i in 0..8 {
                let a1 = (spin_angle + i as f32 * 30.0) * std::f32::consts::PI / 180.0;
                let a2 = (spin_angle + (i + 1) as f32 * 30.0) * std::f32::consts::PI / 180.0;
                draw_line(&mut pixmap, spin_center_x + 7.0 * a1.cos(), spin_center_y + 7.0 * a1.sin(), spin_center_x + 7.0 * a2.cos(), spin_center_y + 7.0 * a2.sin(), 2.0, [label_color[0], label_color[1], label_color[2], 255]);
            }
        } else {
            let label = if look.login_mode { "Sign in" } else { "Unlock" };
            if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
                let tw = measure_text(font, label, 15.0);
                let text_cx = submit_rect.0 + submit_rect.2 / 2.0 - 8.0;
                draw_text_centered(&mut pixmap, font, label, 15.0, text_cx, submit_rect.1 + submit_rect.3 / 2.0 + 5.0, label_color, 1.0);
                // Right arrow
                let ax = text_cx + tw / 2.0 + 12.0;
                let ay = submit_rect.1 + submit_rect.3 / 2.0;
                draw_line(&mut pixmap, ax - 6.0, ay, ax + 6.0, ay, 2.0, [label_color[0], label_color[1], label_color[2], 255]);
                draw_line(&mut pixmap, ax + 6.0, ay, ax + 1.0, ay - 4.0, 2.0, [label_color[0], label_color[1], label_color[2], 255]);
                draw_line(&mut pixmap, ax + 6.0, ay, ax + 1.0, ay + 4.0, 2.0, [label_color[0], label_color[1], label_color[2], 255]);
            }
        }

        // Error / Notice line
        let msg_y = sub_y + sub_h + 22.0;
        if let Some(err) = look.error.as_deref() {
            if let Some(font) = font_reg {
                draw_text_centered(&mut pixmap, font, err, 13.0, cx, msg_y, [error_col[0], error_col[1], error_col[2]], 1.0);
            }
        } else if let Some(not) = look.notice.as_deref() {
            if let Some(font) = font_reg {
                draw_text_centered(&mut pixmap, font, not, 13.0, cx, msg_y, [accent[0], accent[1], accent[2]], 1.0);
            }
        }

        // Hint at card bottom
        if let Some(font) = font_reg {
            let hint = if look.success_t > 0.0 {
                "Welcome"
            } else if look.busy {
                "Checking..."
            } else if look.login_mode {
                "Press Enter to sign in"
            } else {
                "Press Enter to unlock"
            };
            draw_text_centered(&mut pixmap, font, hint, 12.0, cx, card.1 + card.3 - 16.0, faint, 1.0);
        }
    }

    // Power button
    let power_hover = (layout.power.0 - look.pointer.0 as f32).abs() < layout.power.2 / 2.0 &&
                      (layout.power.1 - look.pointer.1 as f32).abs() < layout.power.2 / 2.0;
    let power_color = if look.light { [255, 255, 255, 245] } else { [16, 20, 32, 245] };
    let power_border = if look.light { [255, 255, 255, 160] } else { [255, 255, 255, 36] };
    if power_hover {
        fill_circle(&mut pixmap, layout.power.0, layout.power.1, layout.power.2 * 0.9, [power_color[0], power_color[1], power_color[2], 180]);
    } else {
        fill_circle(&mut pixmap, layout.power.0, layout.power.1, layout.power.2 * 0.9, power_color);
    }
    stroke_circle(&mut pixmap, layout.power.0, layout.power.1, layout.power.2 * 0.9, 1.0, power_border);
    if look.power_open {
        stroke_circle(&mut pixmap, layout.power.0, layout.power.1, layout.power.2 * 0.9 + 3.0, 1.5, [accent[0], accent[1], accent[2], 255]);
    }

    let icon_color = if look.light { [27, 34, 48] } else { [230, 236, 245] };
    for i in 0..=12 {
        let angle = -60.0 + (i as f32) * 240.0 / 12.0;
        let rad = angle * std::f32::consts::PI / 180.0;
        let x1 = layout.power.0 + 9.0 * rad.cos();
        let y1 = layout.power.1 + 9.0 * rad.sin();
        let rad2 = (-60.0 + ((i + 1) as f32) * 240.0 / 12.0) * std::f32::consts::PI / 180.0;
        let x2 = layout.power.0 + 9.0 * rad2.cos();
        let y2 = layout.power.1 + 9.0 * rad2.sin();
        draw_line(&mut pixmap, x1, y1, x2, y2, 2.0, [icon_color[0], icon_color[1], icon_color[2], 255]);
    }
    draw_line(&mut pixmap, layout.power.0, layout.power.1 - 12.0, layout.power.0, layout.power.1 - 2.0, 2.0, [icon_color[0], icon_color[1], icon_color[2], 255]);

    // Power menu (4 rows: Sleep, Lock, Restart, Shut down)
    if look.power_open {
        let menu = layout.power_menu;
        let menu_bg = if look.light { [255, 255, 255, 245] } else { [24, 28, 42, 245] };
        fill_rounded_rect(&mut pixmap, menu.0, menu.1, menu.2, menu.3, 10.0, menu_bg);
        stroke_rounded_rect(&mut pixmap, menu.0, menu.1, menu.2, menu.3, 10.0, 1.0, if look.light { [255, 255, 255, 160] } else { [255, 255, 255, 36] });

        let rows = [
            (0, layout.sleep_row, "Sleep"),
            (1, layout.lock_row, "Lock"),
            (2, layout.restart_row, "Restart"),
            (3, layout.shutdown_row, "Shut down"),
        ];

        for (idx, row, label) in rows {
            let row_hover = row.0 <= look.pointer.0 as f32 && (look.pointer.0 as f32) < row.0 + row.2 &&
                            row.1 <= look.pointer.1 as f32 && (look.pointer.1 as f32) < row.1 + row.3;
            let is_sel = look.power_sel == Some(idx) || row_hover;
            if is_sel {
                fill_rounded_rect(&mut pixmap, row.0, row.1, row.2, row.3, 6.0, [accent[0], accent[1], accent[2], 60]);
            }

            let icon_x = row.0 + 20.0;
            let icon_y = row.1 + row.3 / 2.0;

            match idx {
                0 => {
                    // Sleep: Moon icon
                    let moon_bg = if is_sel {
                        [accent[0] / 2 + 10, accent[1] / 2 + 10, accent[2] / 2 + 10, 255]
                    } else {
                        [menu_bg[0], menu_bg[1], menu_bg[2], 255]
                    };
                    fill_circle(&mut pixmap, icon_x, icon_y, 7.5, [icon_color[0], icon_color[1], icon_color[2], 255]);
                    fill_circle(&mut pixmap, icon_x + 3.2, icon_y - 2.0, 6.2, moon_bg);
                }
                1 => {
                    // Lock: Padlock icon
                    stroke_circle(&mut pixmap, icon_x, icon_y - 3.5, 4.0, 1.8, [icon_color[0], icon_color[1], icon_color[2], 255]);
                    fill_rounded_rect(&mut pixmap, icon_x - 5.5, icon_y - 2.0, 11.0, 9.0, 2.0, [icon_color[0], icon_color[1], icon_color[2], 255]);
                    let key_bg = if is_sel { [255, 255, 255, 255] } else { [menu_bg[0], menu_bg[1], menu_bg[2], 255] };
                    fill_circle(&mut pixmap, icon_x, icon_y + 2.0, 1.4, key_bg);
                }
                2 => {
                    // Restart icon
                    for i in 0..=12 {
                        let angle = (i as f32) * 24.0;
                        let rad = angle * std::f32::consts::PI / 180.0;
                        let x1 = icon_x + 7.0 * rad.cos();
                        let y1 = icon_y + 7.0 * rad.sin();
                        let rad2 = ((i + 1) as f32) * 24.0 * std::f32::consts::PI / 180.0;
                        let x2 = icon_x + 7.0 * rad2.cos();
                        let y2 = icon_y + 7.0 * rad2.sin();
                        draw_line(&mut pixmap, x1, y1, x2, y2, 1.8, [icon_color[0], icon_color[1], icon_color[2], 255]);
                    }
                    draw_line(&mut pixmap, icon_x + 4.0, icon_y - 3.0, icon_x + 7.0, icon_y, 1.8, [icon_color[0], icon_color[1], icon_color[2], 255]);
                    draw_line(&mut pixmap, icon_x + 4.0, icon_y + 3.0, icon_x + 7.0, icon_y, 1.8, [icon_color[0], icon_color[1], icon_color[2], 255]);
                }
                _ => {
                    // Shut down icon
                    for i in 0..=12 {
                        let angle = -60.0 + (i as f32) * 240.0 / 12.0;
                        let rad = angle * std::f32::consts::PI / 180.0;
                        let x1 = icon_x + 7.0 * rad.cos();
                        let y1 = icon_y + 7.0 * rad.sin();
                        let rad2 = (-60.0 + ((i + 1) as f32) * 240.0 / 12.0) * std::f32::consts::PI / 180.0;
                        let x2 = icon_x + 7.0 * rad2.cos();
                        let y2 = icon_y + 7.0 * rad2.sin();
                        draw_line(&mut pixmap, x1, y1, x2, y2, 1.8, [icon_color[0], icon_color[1], icon_color[2], 255]);
                    }
                    draw_line(&mut pixmap, icon_x, icon_y - 9.0, icon_x, icon_y - 2.0, 1.8, [icon_color[0], icon_color[1], icon_color[2], 255]);
                }
            }

            if let Some(font) = font_reg {
                draw_text(&mut pixmap, font, label, 14.0, row.0 + 44.0, row.1 + row.3 / 2.0 + 5.0, icon_color, 1.0);
            }
        }
    }

    // Blend scene toward wallpaper during success transition
    if look.success_t > 0.0 {
        let fade = (look.success_t * 0.85).clamp(0.0, 1.0);
        if let Some(bg_vec) = bg.as_ref() {
            for (px, bg_px) in pixmap.data_mut().chunks_exact_mut(4).zip(bg_vec.chunks_exact(4)) {
                px[0] = (px[0] as f32 * (1.0 - fade) + bg_px[0] as f32 * fade) as u8;
                px[1] = (px[1] as f32 * (1.0 - fade) + bg_px[1] as f32 * fade) as u8;
                px[2] = (px[2] as f32 * (1.0 - fade) + bg_px[2] as f32 * fade) as u8;
                px[3] = (px[3] as f32 * (1.0 - fade) + bg_px[3] as f32 * fade) as u8;
            }
        }
    }

    let data = pixmap.data();
    let mut out = Vec::with_capacity(data.len());
    for px in data.chunks_exact(4) {
        out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Wayland session lock client
// ---------------------------------------------------------------------------

struct LockSurface {
    surface: wl_surface::WlSurface,
    lock_surface: ExtSessionLockSurfaceV1,
    width: u32,
    height: u32,
    bg: Option<Vec<u8>>,
    buffer: Option<wl_buffer::WlBuffer>,
    pending: Option<(u32, u32, u32)>,
}

struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    lock_manager: Option<ExtSessionLockManagerV1>,
    outputs: HashMap<u32, wl_output::WlOutput>,
    output_order: Vec<u32>,
    lock: Option<ExtSessionLockV1>,
    surfaces: Vec<LockSurface>,
    locked: bool,
    finished: bool,
    unlocked: bool,
    shift: bool,
    password: String,
    error: Option<String>,
    busy: bool,
    auth_tx: Sender<Result<bool, String>>,
    auth_rx: Receiver<Result<bool, String>>,
    username: String,
    accent: [u8; 3],
    wallpaper: Option<String>,
    font_reg: Option<FontArc>,
    font_bold: Option<FontArc>,
    clock: String,
    date: String,
    dirty: bool,
    login_mode: bool,
    live_bypass: bool,
    pointer: (f64, f64),
    pointer_size: (u32, u32),
    light: bool,
    show_password: bool,
    power_open: bool,
    error_at: Option<std::time::Instant>,
    notice: Option<String>,
    success_at: Option<std::time::Instant>,
    press_at: Option<std::time::Instant>,
    started: std::time::Instant,
    power_sel: Option<usize>,
    hover_zone: u8,
}

impl State {
    fn begin_success(&mut self) {
        if self.success_at.is_none() {
            self.success_at = Some(std::time::Instant::now());
            self.power_open = false;
            self.error = None;
            self.notice = None;
            self.dirty = true;
        }
    }

    fn activate_power(&mut self, idx: usize) {
        self.power_open = false;
        self.power_sel = None;
        self.dirty = true;
        match idx {
            0 => {
                if self.live_bypass || is_live_boot() {
                    self.notice = Some("Sleep is unavailable in the live session".to_string());
                } else {
                    std::thread::spawn(move || {
                        let res = (|| -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
                            let conn = zbus::blocking::Connection::system()?;
                            let proxy = zbus::blocking::Proxy::new(
                                &conn,
                                "org.freedesktop.UPower",
                                "/org/freedesktop/UPower",
                                "org.freedesktop.UPower",
                            )?;
                            proxy.call_method("Suspend", &())?;
                            Ok(())
                        })();
                        match res {
                            Ok(_) => log("UPower Suspend called successfully"),
                            Err(e) => {
                                let msg = format!("Could not sleep: {e}");
                                log(&msg);
                                toast(&msg);
                            }
                        }
                    });
                }
            }
            1 => {
                self.password.clear();
                self.show_password = false;
                self.error = None;
                self.notice = Some("Session is locked".to_string());
            }
            2 => run_power_lock("reboot"),
            3 => run_power_lock("poweroff"),
            _ => {}
        }
    }

    fn submit(&mut self) {
        if self.busy || self.unlocked || self.success_at.is_some() {
            return;
        }
        self.press_at = Some(std::time::Instant::now());
        self.show_password = false;
        self.power_open = false;
        self.error = None;
        self.notice = None;
        if self.login_mode && self.live_bypass {
            self.begin_success();
            return;
        }
        if self.password.is_empty() {
            self.error = Some("Enter your password".to_string());
            self.error_at = Some(std::time::Instant::now());
            self.dirty = true;
            return;
        }
        self.busy = true;
        self.dirty = true;
        let user = self.username.clone();
        let mut pass = std::mem::take(&mut self.password);
        let tx = self.auth_tx.clone();
        std::thread::spawn(move || {
            let result = pam::authenticate(&user, &pass);
            // Scrub the password bytes before the buffer is reused or freed.
            unsafe {
                for b in pass.as_bytes_mut() {
                    *b = 0;
                }
            }
            let _ = tx.send(result);
        });
    }

    fn key_pressed(&mut self, raw_key: u32) {
        if self.unlocked || self.success_at.is_some() {
            return;
        }
        let code = raw_key.saturating_sub(8);
        if code == 1 {
            if self.power_open {
                self.power_open = false;
                self.power_sel = None;
            } else {
                self.password.clear();
                self.error = None;
                self.notice = None;
                self.show_password = false;
            }
            self.dirty = true;
            return;
        }
        if self.power_open {
            match code {
                103 => {
                    self.power_sel = Some(match self.power_sel {
                        Some(i) => (i + 3) % 4,
                        None => 3,
                    });
                    self.dirty = true;
                    return;
                }
                108 => {
                    self.power_sel = Some(match self.power_sel {
                        Some(i) => (i + 1) % 4,
                        None => 0,
                    });
                    self.dirty = true;
                    return;
                }
                28 | 96 => {
                    if let Some(idx) = self.power_sel {
                        self.activate_power(idx);
                    } else {
                        self.power_open = false;
                        self.dirty = true;
                    }
                    return;
                }
                _ => {}
            }
        }
        if code == 28 || code == 96 {
            self.submit();
            return;
        }
        if self.login_mode && self.live_bypass {
            return;
        }
        match code {
            14 => {
                if !self.password.is_empty() {
                    self.password.pop();
                    self.error = None;
                    self.notice = None;
                    self.dirty = true;
                }
            }
            _ => {
                if let Some(ch) = key_char(code, self.shift) {
                    if self.password.len() < 128 {
                        self.password.push(ch);
                        self.error = None;
                        self.notice = None;
                        self.dirty = true;
                    }
                }
            }
        }
    }
}

/// Evdev key code (key value minus 8) to a character for the US layout.
fn key_char(code: u32, shift: bool) -> Option<char> {
    let pair: (char, char) = match code {
        2 => ('1', '!'),
        3 => ('2', '@'),
        4 => ('3', '#'),
        5 => ('4', '$'),
        6 => ('5', '%'),
        7 => ('6', '^'),
        8 => ('7', '&'),
        9 => ('8', '*'),
        10 => ('9', '('),
        11 => ('0', ')'),
        12 => ('-', '_'),
        13 => ('=', '+'),
        16 => ('q', 'Q'),
        17 => ('w', 'W'),
        18 => ('e', 'E'),
        19 => ('r', 'R'),
        20 => ('t', 'T'),
        21 => ('y', 'Y'),
        22 => ('u', 'U'),
        23 => ('i', 'I'),
        24 => ('o', 'O'),
        25 => ('p', 'P'),
        26 => ('[', '{'),
        27 => (']', '}'),
        30 => ('a', 'A'),
        31 => ('s', 'S'),
        32 => ('d', 'D'),
        33 => ('f', 'F'),
        34 => ('g', 'G'),
        35 => ('h', 'H'),
        36 => ('j', 'J'),
        37 => ('k', 'K'),
        38 => ('l', 'L'),
        39 => (';', ':'),
        40 => ('\'', '"'),
        41 => ('`', '~'),
        43 => ('\\', '|'),
        44 => ('z', 'Z'),
        45 => ('x', 'X'),
        46 => ('c', 'C'),
        47 => ('v', 'V'),
        48 => ('b', 'B'),
        49 => ('n', 'N'),
        50 => ('m', 'M'),
        51 => (',', '<'),
        52 => ('.', '>'),
        53 => ('/', '?'),
        57 => (' ', ' '),
        71 => ('7', '7'),
        72 => ('8', '8'),
        73 => ('9', '9'),
        75 => ('4', '4'),
        76 => ('5', '5'),
        77 => ('6', '6'),
        79 => ('1', '1'),
        80 => ('2', '2'),
        81 => ('3', '3'),
        82 => ('0', '0'),
        _ => return None,
    };
    Some(if shift { pair.1 } else { pair.0 })
}

/// Create a shared-memory buffer with the given ARGB8888 pixels.
fn create_buffer(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<State>,
    bgra: &[u8],
    width: u32,
    height: u32,
) -> Option<wl_buffer::WlBuffer> {
    let size = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if bgra.len() < size {
        return None;
    }
    unsafe {
        let fd = libc::memfd_create(
            b"infinity-lock\0".as_ptr() as *const c_char,
            libc::MFD_CLOEXEC,
        );
        if fd < 0 {
            return None;
        }
        let owned = OwnedFd::from_raw_fd(fd);
        if libc::ftruncate(owned.as_raw_fd(), size as libc::off_t) != 0 {
            return None;
        }
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            owned.as_raw_fd(),
            0,
        );
        if ptr == libc::MAP_FAILED {
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), ptr as *mut u8, size);
        libc::munmap(ptr, size);
        let pool = shm.create_pool(owned.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            (width * 4) as i32,
            wl_shm::Format::Argb8888,
            qh,
            (),
        );
        pool.destroy();
        Some(buffer)
    }
}

fn point_in(px: f64, py: f64, r: (f32, f32, f32, f32)) -> bool {
    px >= r.0 as f64 && px <= (r.0 + r.2) as f64 && py >= r.1 as f64 && py <= (r.1 + r.3) as f64
}

fn run_power_lock(mode: &str) {
    let path = "/usr/bin/infinity-power";
    if let Ok(_child) = std::process::Command::new(path)
        .arg(mode)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        log(&format!("Spawned {} {}", path, mode));
        return;
    }
    let path = "/usr/bin/sudo";
    let _child = std::process::Command::new(path)
        .arg("-n")
        .arg("/usr/bin/infinity-power")
        .arg(mode)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    log(&format!("Fallback spawned {} -n /usr/bin/infinity-power {}", path, mode));
}

fn render_all(state: &mut State, shm: &wl_shm::WlShm, qh: &QueueHandle<State>) {
    let success_t = match state.success_at {
        Some(t) => {
            let raw = (t.elapsed().as_millis() as f32 / 480.0).clamp(0.0, 1.0);
            1.0 - (1.0 - raw).powi(3)
        }
        None => 0.0,
    };
    let press_t = match state.press_at {
        Some(t) => {
            let ms = t.elapsed().as_millis() as f32;
            if ms < 220.0 {
                (std::f32::consts::PI * ms / 220.0).sin().clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
        None => 0.0,
    };
    let look_base = Look {
        username: state.username.clone(),
        password_len: state.password.chars().count(),
        error: state.error.clone(),
        notice: state.notice.clone(),
        busy: state.busy,
        clock: state.clock.clone(),
        date: state.date.clone(),
        accent: state.accent,
        wallpaper: state.wallpaper.clone(),
        login_mode: state.login_mode,
        live_bypass: state.live_bypass,
        light: state.light,
        show_password: state.show_password,
        password_text: if state.show_password { state.password.clone() } else { String::new() },
        shake_dx: match state.error_at {
            Some(t) => {
                let ms = t.elapsed().as_millis() as f32;
                if ms < 450.0 {
                    (ms / 28.0).sin() * 10.0 * (1.0 - ms / 450.0)
                } else {
                    0.0
                }
            }
            None => 0.0,
        },
        power_open: state.power_open,
        power_sel: state.power_sel,
        pointer: state.pointer,
        success_t,
        press_t,
        caret_on: (state.started.elapsed().as_millis() / 530) % 2 == 0,
        anim_ms: state.started.elapsed().as_millis() as u32,
    };
    let fonts = (state.font_reg.clone(), state.font_bold.clone());
    let mut changed = false;
    for surf in state.surfaces.iter_mut() {
        if let Some((serial, cw, ch)) = surf.pending.take() {
            surf.lock_surface.ack_configure(serial);
            if cw != surf.width || ch != surf.height {
                surf.width = cw;
                surf.height = ch;
                surf.bg = None;
            }
        }
        if surf.width == 0 || surf.height == 0 {
            continue;
        }
        if let Some(bgra) =
            render_surface(surf.width, surf.height, &mut surf.bg, &look_base, &fonts)
        {
            if let Some(buffer) = create_buffer(shm, qh, &bgra, surf.width, surf.height) {
                surf.surface.attach(Some(&buffer), 0, 0);
                surf.surface
                    .damage(0, 0, surf.width as i32, surf.height as i32);
                surf.surface.commit();
                if let Some(old) = surf.buffer.replace(buffer) {
                    old.destroy();
                }
                changed = true;
            }
        }
    }
    let _ = changed;
}

// Wayland dispatch glue.

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ignore ExtSessionLockManagerV1);

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" if state.compositor.is_none() => {
                    state.compositor = Some(registry.bind::<wl_compositor::WlCompositor, _, _>(
                        name,
                        version.min(4),
                        qh,
                        (),
                    ));
                }
                "wl_shm" if state.shm.is_none() => {
                    state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(
                        name,
                        version.min(7),
                        qh,
                        (),
                    ));
                }
                "wl_output" => {
                    let output = registry.bind::<wl_output::WlOutput, _, _>(
                        name,
                        version.min(4),
                        qh,
                        (),
                    );
                    let id = output.id().protocol_id();
                    if !state.outputs.contains_key(&id) {
                        state.output_order.push(id);
                        state.outputs.insert(id, output);
                    }
                }
                "ext_session_lock_manager_v1" if state.lock_manager.is_none() => {
                    state.lock_manager = Some(registry.bind::<ExtSessionLockManagerV1, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        {
            if capabilities.contains(wl_seat::Capability::Keyboard) {
                seat.get_keyboard(qh, ());
            }
            if capabilities.contains(wl_seat::Capability::Pointer) {
                seat.get_pointer(qh, ());
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                if let Some(surf) = state.surfaces.iter().find(|s| s.surface.id() == surface.id()) {
                    state.pointer_size = (surf.width, surf.height);
                }
                state.pointer = (surface_x, surface_y);
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer = (surface_x, surface_y);
                let old_zone = state.hover_zone;
                let old_power_sel = state.power_sel;
                let mut zone = 0u8;
                let (w, h) = state.pointer_size;
                if w > 0 && h > 0 {
                    let layout = login_layout(w, h, 0.0);
                    let (px, py) = state.pointer;
                    let (pcx, pcy, pr) = layout.power;
                    let power_rect = (pcx - pr, pcy - pr, 2.0 * pr, 2.0 * pr);
                    if state.power_open {
                        if point_in(px, py, layout.sleep_row) {
                            zone = 2;
                            state.power_sel = Some(0);
                        } else if point_in(px, py, layout.lock_row) {
                            zone = 3;
                            state.power_sel = Some(1);
                        } else if point_in(px, py, layout.restart_row) {
                            zone = 4;
                            state.power_sel = Some(2);
                        } else if point_in(px, py, layout.shutdown_row) {
                            zone = 5;
                            state.power_sel = Some(3);
                        } else if point_in(px, py, power_rect) {
                            zone = 1;
                        }
                    } else {
                        if point_in(px, py, power_rect) {
                            zone = 1;
                        } else if point_in(px, py, layout.eye) {
                            zone = 6;
                        } else if point_in(px, py, layout.submit) {
                            zone = 7;
                        } else if state.login_mode && state.live_bypass && point_in(px, py, enter_button_rect(w, h)) {
                            zone = 8;
                        }
                    }
                }
                state.hover_zone = zone;
                if state.hover_zone != old_zone || state.power_sel != old_power_sel || state.power_open {
                    state.dirty = true;
                }
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(button_state),
                ..
            } => {
                if button_state == wl_pointer::ButtonState::Pressed && button == 0x110 {
                    if state.unlocked || state.success_at.is_some() {
                        return;
                    }
                    let (w, h) = state.pointer_size;
                    if w > 0 && h > 0 {
                        let layout = login_layout(w, h, 0.0);
                        let (px, py) = state.pointer;

                        // Check power button (circle bbox)
                        let (pcx, pcy, pr) = layout.power;
                        let power_rect = (pcx - pr, pcy - pr, 2.0 * pr, 2.0 * pr);
                        if point_in(px, py, power_rect) {
                            state.power_open = !state.power_open;
                            state.power_sel = None;
                            state.dirty = true;
                            return;
                        }

                        if state.power_open {
                            if point_in(px, py, layout.sleep_row) {
                                state.activate_power(0);
                                return;
                            }
                            if point_in(px, py, layout.lock_row) {
                                state.activate_power(1);
                                return;
                            }
                            if point_in(px, py, layout.restart_row) {
                                state.activate_power(2);
                                return;
                            }
                            if point_in(px, py, layout.shutdown_row) {
                                state.activate_power(3);
                                return;
                            }
                            state.power_open = false;
                            state.power_sel = None;
                            state.dirty = true;
                            return;
                        }

                        if state.login_mode && state.live_bypass {
                            state.begin_success();
                            return;
                        }

                        if point_in(px, py, layout.eye) {
                            state.show_password = !state.show_password;
                            state.dirty = true;
                            return;
                        }

                        if point_in(px, py, layout.submit) {
                            state.submit();
                            return;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(key_state),
                ..
            } => {
                if key_state == wl_keyboard::KeyState::Pressed {
                    state.key_pressed(key);
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed, ..
            } => {
                state.shift = (mods_depressed & 1) != 0;
            }
            // The keymap fd is closed when its OwnedFd is dropped here; the
            // lock screen uses a fixed US layout table.
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn event(
        state: &mut Self,
        _lock: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => {
                state.locked = true;
                log("session locked (ext-session-lock-v1)");
            }
            ext_session_lock_v1::Event::Finished => {
                state.finished = true;
                log("compositor refused or ended the session lock");
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ()> for State {
    fn event(
        state: &mut Self,
        lock_surface: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            if let Some(surf) = state
                .surfaces
                .iter_mut()
                .find(|s| s.lock_surface.id() == lock_surface.id())
            {
                surf.pending = Some((serial, width, height));
                state.dirty = true;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

fn resolve_wallpaper(prefs: &DesktopPrefs, home: &str) -> Option<String> {
    if let Some(path) = prefs.wallpaper.strip_prefix("image:") {
        if !path.is_empty() && std::path::Path::new(path).is_file() {
            return Some(path.to_string());
        }
        return None;
    }
    let preset = prefs.wallpaper.as_str();
    let user_file = format!("{home}/.local/share/backgrounds/infinity/{preset}.png");
    if std::path::Path::new(&user_file).is_file() {
        return Some(user_file);
    }
    icons::wallpaper_file(preset)
}

fn main() {
    // `--login` is the session login gate started by infinity-session before
    // the taskbar: the live image gets Enter/click-to-enter with no password,
    // an installed system requires real PAM authentication.
    let login_mode = std::env::args().skip(1).any(|arg| arg == "--login");
    // Real uid, resolved through /etc/passwd (never $USER).
    let uid = unsafe { libc::getuid() };
    let Some((username, home)) = account_for_uid(uid) else {
        log(&format!("cannot resolve uid {uid} in /etc/passwd; not locking"));
        if login_mode {
            std::process::exit(2);
        }
        return;
    };

    let live_boot = is_live_boot();
    let live_bypass = login_mode && live_boot && username == "live";
    log(&format!(
        "mode: {} user={username} live_boot={live_boot} live_bypass={live_bypass}",
        if login_mode { "login-gate" } else { "lock" }
    ));

    // Fail safely for accounts without a usable password (the live image
    // user): explain it instead of locking the user out. On an installed
    // system the login gate never bypasses authentication: PAM stays in
    // charge and the status is only shown as a hint.
    let mut initial_error: Option<String> = None;
    if let Some(status) = password_status(&username) {
        if status != "P" {
            if !login_mode {
                let msg = format!(
                    "Lock not available: account '{username}' has no usable password (status {status}). Set a password in Settings first."
                );
                log(&msg);
                toast(&msg);
                return;
            }
            let msg = format!(
                "Account '{username}' has no usable password (status {status})."
            );
            log(&msg);
            initial_error = Some(msg);
        }
    }

    let prefs = system::load_prefs();
    let accent = [
        prefs.accent.r(),
        prefs.accent.g(),
        prefs.accent.b(),
    ];
    let wallpaper = resolve_wallpaper(&prefs, &home);
    let font_reg = load_font(&[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
    ]);
    let font_bold = load_font(&[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
    ]);
    if font_reg.is_none() {
        log("warning: no font file found; lock screen text will be empty");
    }

    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("Cannot lock the session: no Wayland display ({err})");
            log(&msg);
            toast(&msg);
            if login_mode {
                std::process::exit(2);
            }
            return;
        }
    };
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let _registry = conn.display().get_registry(&qh, ());

    let (clock, date) = system::clock_strings(&prefs);
    let (auth_tx, auth_rx) = channel::<Result<bool, String>>();
    let mut state = State {
        compositor: None,
        shm: None,
        seat: None,
        lock_manager: None,
        outputs: HashMap::new(),
        output_order: Vec::new(),
        lock: None,
        surfaces: Vec::new(),
        locked: false,
        finished: false,
        unlocked: false,
        shift: false,
        password: String::new(),
        error: if live_bypass { None } else { initial_error },
        busy: false,
        auth_tx,
        auth_rx,
        username,
        accent,
        wallpaper,
        font_reg,
        font_bold,
        clock,
        date,
        dirty: true,
        login_mode,
        live_bypass,
        pointer: (0.0, 0.0),
        pointer_size: (0, 0),
        light: lock_light(),
        show_password: false,
        power_open: false,
        error_at: None,
        notice: None,
        success_at: None,
        press_at: None,
        started: std::time::Instant::now(),
        power_sel: None,
        hover_zone: 0,
    };

    if let Err(err) = queue.roundtrip(&mut state) {
        log(&format!("Wayland roundtrip failed: {err}"));
        return;
    }
    if state.compositor.is_none() || state.shm.is_none() || state.lock_manager.is_none() {
        let msg = "Cannot lock the session: the compositor has no ext-session-lock-v1 support";
        log(msg);
        toast(msg);
        if login_mode {
            std::process::exit(2);
        }
        return;
    }
    let compositor = state.compositor.clone().unwrap();
    let manager = state.lock_manager.clone().unwrap();

    // Lock the session and create one lock surface for every output at once
    // (the protocol asks clients to do this right after ext_session_lock_v1).
    let lock = manager.lock(&qh, ());
    state.lock = Some(lock.clone());
    for id in state.output_order.clone() {
        let Some(output) = state.outputs.get(&id).cloned() else {
            continue;
        };
        let surface = compositor.create_surface(&qh, ());
        let lock_surface = lock.get_lock_surface(&surface, &output, &qh, ());
        state.surfaces.push(LockSurface {
            surface,
            lock_surface,
            width: 0,
            height: 0,
            bg: None,
            buffer: None,
            pending: None,
        });
    }
    if state.surfaces.is_empty() {
        log("no outputs reported by the compositor; cannot create a lock surface");
        let _ = lock.destroy();
        if login_mode {
            std::process::exit(2);
        }
        return;
    }
    let _ = queue.roundtrip(&mut state);

    let mut last_caret_phase = (state.started.elapsed().as_millis() / 530) % 2 == 0;

    // Main loop: Wayland events, PAM result, clock tick.
    loop {
        if state.unlocked || state.finished {
            break;
        }
        if let Some(t) = state.success_at {
            if t.elapsed().as_millis() >= 480 {
                state.unlocked = true;
                break;
            }
        }
        // Auth result from the worker thread.
        while let Ok(result) = state.auth_rx.try_recv() {
            state.busy = false;
            state.dirty = true;
            match result {
                Ok(true) => {
                    state.begin_success();
                }
                Ok(false) => {
                    state.error = Some("Incorrect password. Try again.".to_string());
                    state.error_at = Some(std::time::Instant::now());
                    state.show_password = false;
                }
                Err(msg) => {
                    state.error = Some(format!("Cannot verify password: {msg}"));
                    state.error_at = Some(std::time::Instant::now());
                    state.show_password = false;
                }
            }
        }
        if state.success_at.is_none() {
            let caret_phase = (state.started.elapsed().as_millis() / 530) % 2 == 0;
            if caret_phase != last_caret_phase {
                last_caret_phase = caret_phase;
                state.dirty = true;
            }
        }
        // Live clock (and date) update.
        let (clock, date) = system::clock_strings(&prefs);
        if clock != state.clock || date != state.date {
            state.clock = clock;
            state.date = date;
            state.dirty = true;
        }
        if state.unlocked || state.finished {
            break;
        }
        if state.dirty {
            if let Some(shm) = state.shm.clone() {
                render_all(&mut state, &shm, &qh);
                state.dirty = false;
            }
        }
        if let Err(err) = queue.flush() {
            log(&format!("Wayland flush failed: {err}"));
            state.finished = true;
            break;
        }
        if let Some(guard) = queue.prepare_read() {
            let fd = guard.connection_fd().as_raw_fd();
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let shaking = state.error_at.map(|t| t.elapsed().as_millis() < 450).unwrap_or(false);
            let pressing = state.press_at.map(|t| t.elapsed().as_millis() < 220).unwrap_or(false);
            let animating = state.success_at.is_some() || state.busy;
            if shaking || pressing || animating {
                state.dirty = true;
            }
            let timeout_ms = if shaking || pressing || animating { 16 } else { 200 };
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                let _ = guard.read();
            }
        }
        if let Err(err) = queue.dispatch_pending(&mut state) {
            log(&format!("Wayland dispatch failed: {err}"));
            state.finished = true;
            break;
        }
    }

    if state.unlocked {
        // Unlock first, then destroy the lock surfaces, then sync with the
        // compositor so the unlock request is processed before we exit.
        if let Some(lock) = state.lock.take() {
            lock.unlock_and_destroy();
        }
        for surf in state.surfaces.drain(..) {
            surf.lock_surface.destroy();
            surf.surface.destroy();
            if let Some(buffer) = surf.buffer {
                buffer.destroy();
            }
        }
        let _ = queue.roundtrip(&mut state);
        log(if login_mode {
            "login gate unlocked"
        } else {
            "session unlocked"
        });
        if login_mode {
            std::process::exit(0);
        }
    } else if login_mode {
        // The gate ended without authentication (compositor refused the lock
        // or the session ended): infinity-session decides whether a live
        // fallback is allowed; an installed system stays locked out.
        log("login gate ended without authentication");
        std::process::exit(2);
    } else {
        // Never exit while the session is still locked: if the lock was not
        // granted (finished) there is nothing to release; otherwise keep the
        // process alive so the session stays locked as the protocol requires.
        if !state.locked {
            if let Some(lock) = state.lock.take() {
                let _ = lock.destroy();
            }
            let msg = "Session lock was refused by the compositor (is another lock screen active?)";
            log(msg);
            toast(msg);
        } else {
            log("lock screen ended unexpectedly while locked; keeping the session locked");
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
    }
}
