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
//!
//! Keyboard input is handled by dynamically loading `libxkbcommon` via `dlopen`.
//! It uses the compositor's XKB keymap to support system layouts, including
//! AltGr, dead-key composition, Caps Lock indicators, and key repeat; if the
//! library is unavailable, it falls back to a built-in US keymap. The UI
//! layout is flow-based, ensuring elements remain visible and non-overlapping
//! across both small and large display resolutions.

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

mod xkb {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int, c_void};
    use std::ptr;

    #[derive(Debug, Clone, Copy)]
    pub enum Action { Submit, Escape, Backspace, DeleteWord, ClearAll, Up, Down }

    #[derive(Debug, Clone)]
    pub enum KeyOutcome { None, Text(String), Action(Action) }

    pub struct Keyboard {
        handle: *mut c_void,
        ctx: *mut c_void,
        keymap: *mut c_void,
        state: *mut c_void,
        comp_table: *mut c_void,
        comp_state: *mut c_void,
        xkb_context_unref: unsafe extern "C" fn(*mut c_void),
        xkb_keymap_unref: unsafe extern "C" fn(*mut c_void),
        xkb_state_unref: unsafe extern "C" fn(*mut c_void),
        xkb_state_update_mask: unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32, u32),
        xkb_state_mod_name_is_active: unsafe extern "C" fn(*mut c_void, *const c_char, u32) -> c_int,
        xkb_state_key_get_one_sym: unsafe extern "C" fn(*mut c_void, u32) -> u32,
        xkb_state_key_get_utf8: unsafe extern "C" fn(*mut c_void, u32, *mut c_char, usize) -> c_int,
        xkb_keymap_key_repeats: unsafe extern "C" fn(*mut c_void, u32) -> c_int,
        xkb_compose_table_unref: unsafe extern "C" fn(*mut c_void),
        xkb_compose_state_unref: unsafe extern "C" fn(*mut c_void),
        xkb_compose_state_feed: unsafe extern "C" fn(*mut c_void, u32) -> c_int,
        xkb_compose_state_get_status: unsafe extern "C" fn(*mut c_void) -> c_int,
        xkb_compose_state_get_utf8: unsafe extern "C" fn(*mut c_void, *mut c_char, usize) -> c_int,
        xkb_compose_state_reset: unsafe extern "C" fn(*mut c_void),
    }

    impl Keyboard {
        pub fn from_keymap_string(text: &str) -> Option<Self> {
            let lib = unsafe { libc::dlopen(b"libxkbcommon.so.0\0".as_ptr() as _, libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if lib.is_null() { return None; }

            macro_rules! sym { ($n:expr) => {{
                // SAFETY: Caller must ensure `lib` is a valid handle obtained via `dlopen`.
                let s = libc::dlsym(lib, concat!($n, "\0").as_ptr() as _);
                if s.is_null() { libc::dlclose(lib); return None; }
                s
            }}}

            unsafe {
                let xkb_context_new: unsafe extern "C" fn(u32) -> *mut c_void = std::mem::transmute(sym!("xkb_context_new"));
                let ctx = xkb_context_new(0);
                if ctx.is_null() { libc::dlclose(lib); return None; }

                let cstr = match CString::new(text) { Ok(c) => c, Err(_) => { let unref: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(sym!("xkb_context_unref")); unref(ctx); libc::dlclose(lib); return None; } };
                let xkb_keymap_new_from_string: unsafe extern "C" fn(*mut c_void, *const c_char, u32, u32) -> *mut c_void = std::mem::transmute(sym!("xkb_keymap_new_from_string"));
                let keymap = xkb_keymap_new_from_string(ctx, cstr.as_ptr(), 1, 0);
                if keymap.is_null() { 
                    let unref: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(sym!("xkb_context_unref"));
                    unref(ctx); libc::dlclose(lib); return None; 
                }

                let xkb_state_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void = std::mem::transmute(sym!("xkb_state_new"));
                let state = xkb_state_new(keymap);
                if state.is_null() { 
                    let ku: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(sym!("xkb_keymap_unref"));
                    let cu: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(sym!("xkb_context_unref"));
                    ku(keymap); cu(ctx); libc::dlclose(lib); return None; 
                }

                let locale = std::env::var("LC_ALL").or(std::env::var("LC_CTYPE")).or(std::env::var("LANG")).unwrap_or_else(|_| "en_US.UTF-8".into());
                let l_cstr = CString::new(locale).unwrap_or_else(|_| CString::new("en_US.UTF-8").unwrap());
                let comp_table: unsafe extern "C" fn(*mut c_void, *const c_char, u32) -> *mut c_void = std::mem::transmute(sym!("xkb_compose_table_new_from_locale"));
                let ct = comp_table(ctx, l_cstr.as_ptr(), 0);
                let cs = if !ct.is_null() {
                    let csn: unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void = std::mem::transmute(sym!("xkb_compose_state_new"));
                    csn(ct, 0)
                } else { ptr::null_mut() };

                Some(Self {
                    handle: lib, ctx, keymap, state, comp_table: ct, comp_state: cs,
                    xkb_context_unref: std::mem::transmute(sym!("xkb_context_unref")),
                    xkb_keymap_unref: std::mem::transmute(sym!("xkb_keymap_unref")),
                    xkb_state_unref: std::mem::transmute(sym!("xkb_state_unref")),
                    xkb_state_update_mask: std::mem::transmute(sym!("xkb_state_update_mask")),
                    xkb_state_mod_name_is_active: std::mem::transmute(sym!("xkb_state_mod_name_is_active")),
                    xkb_state_key_get_one_sym: std::mem::transmute(sym!("xkb_state_key_get_one_sym")),
                    xkb_state_key_get_utf8: std::mem::transmute(sym!("xkb_state_key_get_utf8")),
                    xkb_keymap_key_repeats: std::mem::transmute(sym!("xkb_keymap_key_repeats")),
                    xkb_compose_table_unref: std::mem::transmute(sym!("xkb_compose_table_unref")),
                    xkb_compose_state_unref: std::mem::transmute(sym!("xkb_compose_state_unref")),
                    xkb_compose_state_feed: std::mem::transmute(sym!("xkb_compose_state_feed")),
                    xkb_compose_state_get_status: std::mem::transmute(sym!("xkb_compose_state_get_status")),
                    xkb_compose_state_get_utf8: std::mem::transmute(sym!("xkb_compose_state_get_utf8")),
                    xkb_compose_state_reset: std::mem::transmute(sym!("xkb_compose_state_reset")),
                })
            }
        }

        pub fn update_modifiers(&mut self, d: u32, l: u32, lo: u32, g: u32) {
            // SAFETY: FFI call with valid pointers
            unsafe { (self.xkb_state_update_mask)(self.state, d, l, lo, 0, 0, g) }
        }

        pub fn caps_lock(&self) -> bool {
            // SAFETY: FFI call with valid pointers
            unsafe { (self.xkb_state_mod_name_is_active)(self.state, b"Lock\0".as_ptr() as _, 4) == 1 }
        }

        pub fn reset_compose(&mut self) {
            if !self.comp_state.is_null() { unsafe { (self.xkb_compose_state_reset)(self.comp_state) } }
        }

        fn is_valid_text(s: &str) -> Option<String> {
            let s = s.trim_matches(|c: char| c < ' ' || c == '\x7f');
            if s.is_empty() { None } else { Some(s.to_string()) }
        }

        pub fn key(&mut self, evdev: u32) -> KeyOutcome {
            let sym = unsafe { (self.xkb_state_key_get_one_sym)(self.state, evdev + 8) };
            
            // Check for restricted modifiers: Mod1 (Alt) must not output text
            let mod1 = unsafe { (self.xkb_state_mod_name_is_active)(self.state, b"Mod1\0".as_ptr() as _, 8) == 1 };
            
            match sym {
                0xff0d | 0xff8d => KeyOutcome::Action(Action::Submit),
                0xff1b => KeyOutcome::Action(Action::Escape),
                0xff08 => KeyOutcome::Action(Action::Backspace),
                0xff52 => KeyOutcome::Action(Action::Up),
                0xff54 => KeyOutcome::Action(Action::Down),
                _ if mod1 => KeyOutcome::None,
                _ => {
                    let ctrl = unsafe { (self.xkb_state_mod_name_is_active)(self.state, b"Control\0".as_ptr() as _, 8) == 1 };
                    if ctrl {
                        return match sym { 0x75 | 0x55 => KeyOutcome::Action(Action::ClearAll), 0x77 | 0x57 => KeyOutcome::Action(Action::DeleteWord), _ => KeyOutcome::None };
                    }

                    if !self.comp_state.is_null() && ((0xfe50..=0xfe6f).contains(&sym) || unsafe { (self.xkb_compose_state_get_status)(self.comp_state) == 1 }) {
                        unsafe { (self.xkb_compose_state_feed)(self.comp_state, sym) };
                        match unsafe { (self.xkb_compose_state_get_status)(self.comp_state) } {
                            1 => KeyOutcome::None,
                            2 => {
                                let mut buf = [0u8; 64];
                                let len = unsafe { (self.xkb_compose_state_get_utf8)(self.comp_state, buf.as_mut_ptr() as _, 64) };
                                let res = if len > 0 { Self::is_valid_text(String::from_utf8_lossy(&buf[..len.min(63) as usize]).as_ref()) } else { None };
                                self.reset_compose();
                                res.map(KeyOutcome::Text).unwrap_or(KeyOutcome::None)
                            },
                            _ => { self.reset_compose(); KeyOutcome::None },
                        }
                    } else {
                        let mut buf = [0u8; 64];
                        let len = unsafe { (self.xkb_state_key_get_utf8)(self.state, evdev + 8, buf.as_mut_ptr() as _, 64) };
                        if len < 1 || len > 64 { KeyOutcome::None }
                        else { Self::is_valid_text(String::from_utf8_lossy(&buf[..len as usize]).as_ref()).map(KeyOutcome::Text).unwrap_or(KeyOutcome::None) }
                    }
                }
            }
        }

        pub fn key_repeats(&self, evdev: u32) -> bool { unsafe { (self.xkb_keymap_key_repeats)(self.keymap, evdev + 8) != 0 } }
    }

    impl Drop for Keyboard {
        fn drop(&mut self) {
            unsafe {
                if !self.comp_state.is_null() { (self.xkb_compose_state_unref)(self.comp_state) };
                if !self.comp_table.is_null() { (self.xkb_compose_table_unref)(self.comp_table) };
                (self.xkb_state_unref)(self.state);
                (self.xkb_keymap_unref)(self.keymap);
                (self.xkb_context_unref)(self.ctx);
                libc::dlclose(self.handle);
            }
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

fn load_avatar_rgba(path: &std::path::Path) -> Option<std::sync::Arc<Vec<u8>>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    if !(1..=10 * 1024 * 1024).contains(&len) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return None;
    }
    let side = w.min(h);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = image::imageops::crop_imm(&img, x, y, side, side).to_image();
    let resized = image::imageops::resize(&cropped, 256, 256, FilterType::Triangle);
    Some(std::sync::Arc::new(resized.into_raw()))
}

fn draw_avatar_circle(pixmap: &mut Pixmap, rgba: &[u8], cx: f32, cy: f32, r: f32) {
    if r <= 0.0 || rgba.len() < 256 * 256 * 4 {
        return;
    }
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let pad = 1.5_f32;
    let min_x = ((cx - r - pad).floor() as i32).max(0);
    let max_x = ((cx + r + pad).ceil() as i32).min(pw - 1);
    let min_y = ((cy - r - pad).floor() as i32).max(0);
    let max_y = ((cy + r + pad).ceil() as i32).min(ph - 1);
    let pixels = pixmap.pixels_mut();
    for py in min_y..=max_y {
        let dy = (py as f32 + 0.5) - cy;
        for px in min_x..=max_x {
            let dx = (px as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > r + 0.75 {
                continue;
            }
            let cov = ((r + 0.75 - dist) / 1.5).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let u = ((dx + r) / (2.0 * r)).clamp(0.0, 0.999999);
            let v = ((dy + r) / (2.0 * r)).clamp(0.0, 0.999999);
            let sx = ((u * 256.0) as usize).min(255);
            let sy = ((v * 256.0) as usize).min(255);
            let idx = (sy * 256 + sx) * 4;
            let sr = rgba[idx] as f32 / 255.0;
            let sg = rgba[idx + 1] as f32 / 255.0;
            let sb = rgba[idx + 2] as f32 / 255.0;
            let sa = (rgba[idx + 3] as f32 / 255.0) * cov;
            if sa <= 0.0 {
                continue;
            }
            let dst = &mut pixels[(py * pw + px) as usize];
            let dr = dst.red() as f32 / 255.0;
            let dg = dst.green() as f32 / 255.0;
            let db = dst.blue() as f32 / 255.0;
            let da = dst.alpha() as f32 / 255.0;
            let inv = 1.0 - sa;
            let out_a = sa + da * inv;
            let out_r = (sr * sa + dr * da * inv) / out_a.max(1e-6);
            let out_g = (sg * sa + dg * da * inv) / out_a.max(1e-6);
            let out_b = (sb * sa + db * da * inv) / out_a.max(1e-6);
            *dst = tiny_skia::Color::from_rgba(out_r, out_g, out_b, out_a)
                .unwrap_or(tiny_skia::Color::TRANSPARENT)
                .premultiply()
                .to_color_u8();
        }
    }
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

/// Shrink text size to fit max_w, then truncate char-safely.
fn fit_text(font: &FontArc, text: &str, size: f32, max_w: f32, min_size: f32) -> (String, f32) {
    let mut current_size = size;
    while current_size >= min_size {
        if measure_text(font, text, current_size) <= max_w {
            return (text.to_string(), current_size);
        }
        current_size -= 1.0;
    }
    let mut s = String::new();
    let ellipsis = "…";
    for c in text.chars() {
        let test = format!("{}{}", s, c);
        if measure_text(font, &format!("{}{}", test, ellipsis), min_size) > max_w { break; }
        s.push(c);
    }
    s.push_str(ellipsis);
    (s, min_size)
}

/// Draw text centered at (cx, baseline) within max_w using fit_text.
fn draw_text_fitted_centered(pixmap: &mut Pixmap, font: &FontArc, text: &str, size: f32, min_size: f32, cx: f32, baseline: f32, max_w: f32, color: [u8; 3], alpha: f32) {
    let (t, s) = fit_text(font, text, size, max_w, min_size);
    draw_text_centered(pixmap, font, &t, s, cx, baseline, color, alpha);
}

/// Word wrap text into a vector of strings, max_lines, with ellipsis on last.
fn wrap_text(font: &FontArc, text: &str, size: f32, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut current_line = String::new();
    for word in words {
        let test = if current_line.is_empty() { word.to_string() } else { format!("{} {}", current_line, word) };
        if measure_text(font, &test, size) <= max_w {
            current_line = test;
        } else {
            if !current_line.is_empty() { lines.push(current_line); }
            current_line = word.to_string();
        }
    }
    if !current_line.is_empty() { lines.push(current_line); }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let candidate = format!("{}…", last);
            *last = fit_text(font, &candidate, size, max_w, size).0;
        }
    }
    lines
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoginLayout {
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
    pub enter_btn: (f32, f32, f32, f32),
    pub clock_size: f32,
    pub clock_baseline: f32,
    pub date_size: f32,
    pub date_pill: (f32, f32, f32, f32),
    pub title_size: f32,
    pub title_baseline: f32,
    pub subtitle_size: f32,
    pub subtitle_baseline: f32,
    pub user_size: f32,
    pub caps_baseline: Option<f32>,
    pub msg_baseline: f32,
    pub hint_baseline: f32,
}

pub fn login_layout(w: u32, h: u32, shake_dx: f32, live_bypass: bool, caps_lock: bool) -> LoginLayout {
    let wf = w as f32;
    let hf = h as f32;

    let scale = (hf / 720.0).clamp(0.65, 1.25);

    // Card center x must strictly track (w/2 + shake_dx) so card center = w/2 when shake_dx = 0
    let cx = wf / 2.0 + shake_dx;

    let max_pw = (wf - 48.0).max(180.0);
    let pw_w = (wf * 0.36).clamp(180.0, 420.0).min(max_pw);
    let card_w = (pw_w + 80.0).clamp(220.0, (wf - 24.0).max(220.0)).min(wf.max(220.0));
    let card_x = cx - card_w / 2.0;

    // Unanchored stack vertical sizing
    let clock_size = (hf * 0.12 * scale).clamp(32.0, 110.0);
    let date_size = (15.0 * scale).clamp(11.0, 18.0);
    let date_h = (26.0 * scale).clamp(18.0, 30.0);
    let date_gap = (8.0 * scale).clamp(4.0, 10.0);
    let card_gap = (10.0 * scale).clamp(6.0, 14.0);

    let avatar_r = ((hf * 0.045).clamp(24.0, 48.0) * scale).clamp(20.0, 48.0);
    let avatar_top_pad = (12.0 * scale).clamp(8.0, 16.0);
    let avatar_cy_rel = avatar_top_pad + avatar_r;
    let avatar_bottom_rel = avatar_cy_rel + avatar_r;

    let user_size = (18.0 * scale).clamp(14.0, 22.0);
    let user_gap = (14.0 * scale).clamp(8.0, 18.0);
    let user_baseline_rel = avatar_bottom_rel + user_gap;

    let pw_box_gap = (10.0 * scale).clamp(6.0, 14.0);
    let pw_box_y_rel = user_baseline_rel + pw_box_gap;
    let pw_box_h = ((hf * 0.06).clamp(34.0, 44.0) * scale).clamp(30.0, 44.0);

    let show_caps = caps_lock && !live_bypass;
    let caps_gap = (18.0 * scale).clamp(15.0, 22.0);
    let caps_baseline_rel = if show_caps { Some(pw_box_y_rel + pw_box_h + caps_gap) } else { None };

    let submit_gap = (10.0 * scale).clamp(6.0, 12.0);
    let caps_submit_gap = (16.0 * scale).clamp(12.0, 20.0);
    let submit_y_rel = match caps_baseline_rel {
        Some(cb) => cb + caps_submit_gap,
        None => pw_box_y_rel + pw_box_h + submit_gap,
    };
    let submit_h = pw_box_h;

    let title_size = (26.0 * scale).clamp(20.0, 34.0);
    let title_gap = (16.0 * scale).clamp(10.0, 22.0);
    let title_baseline_rel = avatar_bottom_rel + title_gap;

    let subtitle_size = (15.0 * scale).clamp(12.0, 18.0);
    let subtitle_gap = (16.0 * scale).clamp(12.0, 20.0);
    let subtitle_baseline_rel = title_baseline_rel + subtitle_gap;

    let enter_btn_gap = (10.0 * scale).clamp(6.0, 14.0);
    let enter_btn_y_rel = subtitle_baseline_rel + enter_btn_gap;
    let enter_btn_h = submit_h;

    let active_btn_bottom_rel = if live_bypass {
        enter_btn_y_rel + enter_btn_h
    } else {
        submit_y_rel + submit_h
    };

    let msg_gap = (16.0 * scale).clamp(10.0, 20.0);
    let msg_baseline_rel = active_btn_bottom_rel + msg_gap;

    let hint_gap = (18.0 * scale).clamp(12.0, 22.0);
    let hint_baseline_rel = msg_baseline_rel + hint_gap;

    let card_bottom_pad = (12.0 * scale).clamp(8.0, 16.0);
    let card_h = hint_baseline_rel + card_bottom_pad;

    // Distribute vertical slack so the clock+card stack is nicely centered vertically
    let stack_h = clock_size + date_gap + date_h + card_gap + card_h;
    let slack = (hf - stack_h).max(0.0);

    let min_top = (hf * 0.03).clamp(6.0, 24.0);
    let clock_top = min_top + slack * 0.28;
    let clock_baseline = clock_top + clock_size;

    let date_y = clock_baseline + date_gap;
    let date_pill = (0.0, date_y, 0.0, date_h);
    let date_pill_bottom = date_y + date_h;

    let card_top = date_pill_bottom + card_gap;
    let card = (card_x, card_top, card_w, card_h);

    let avatar_cy = card_top + avatar_cy_rel;
    let user_baseline = card_top + user_baseline_rel;
    let pw_box_y = card_top + pw_box_y_rel;
    let box_x = cx - pw_w / 2.0;
    let pw_box = (box_x, pw_box_y, pw_w, pw_box_h);
    let eye = (box_x + pw_w - 40.0, pw_box_y + 4.0, 34.0, pw_box_h - 8.0);

    let caps_baseline = caps_baseline_rel.map(|cb| card_top + cb);

    let submit_y = card_top + submit_y_rel;
    let submit = (box_x, submit_y, pw_w, submit_h);

    let title_baseline = card_top + title_baseline_rel;
    let subtitle_baseline = card_top + subtitle_baseline_rel;

    let enter_w = (wf * 0.22).clamp(180.0, 280.0).min(card_w - 32.0).max(80.0_f32.min(card_w - 16.0));
    let enter_btn_x = cx - enter_w / 2.0;
    let enter_btn_y = card_top + enter_btn_y_rel;
    let enter_btn = (enter_btn_x, enter_btn_y, enter_w, enter_btn_h);

    let msg_baseline = card_top + msg_baseline_rel;
    let hint_baseline = card_top + hint_baseline_rel;

    let (final_pw_box, final_eye, final_submit, final_enter_btn) = if live_bypass {
        (
            enter_btn,
            (enter_btn.0 + enter_btn.2 - 40.0, enter_btn.1 + 4.0, 34.0, enter_btn.3 - 8.0),
            enter_btn,
            enter_btn,
        )
    } else {
        (pw_box, eye, submit, submit)
    };

    // Power Circle & Power Menu (Bottom Right)
    let power_r = 20.0;
    let power_cx = wf - 36.0;
    let power_cy = hf - 36.0;
    let power = (power_cx, power_cy, power_r);

    let menu_w = 210.0;
    let menu_h = 192.0;
    let menu_x = (wf - 220.0).clamp(10.0, (wf - menu_w - 10.0).max(10.0));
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
        pw_box: final_pw_box,
        eye: final_eye,
        submit: final_submit,
        power,
        power_menu,
        sleep_row,
        lock_row,
        restart_row,
        shutdown_row,
        enter_btn: final_enter_btn,
        clock_size,
        clock_baseline,
        date_size,
        date_pill,
        title_size,
        title_baseline,
        subtitle_size,
        subtitle_baseline,
        user_size,
        caps_baseline,
        msg_baseline,
        hint_baseline,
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
    username: String, display_name: String, avatar: Option<std::sync::Arc<Vec<u8>>>, password_len: usize, error: Option<String>, notice: Option<String>, busy: bool,
    clock: String, date: String, accent: [u8; 3], wallpaper: Option<String>, login_mode: bool,
    live_bypass: bool, light: bool, show_password: bool, password_text: String, shake_dx: f32,
    power_open: bool, power_sel: Option<usize>, pointer: (f64, f64), success_t: f32, press_t: f32,
    caret_on: bool, anim_ms: u32, caps_lock: bool,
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
    let layout = login_layout(wf as u32, hf as u32, look.shake_dx, look.live_bypass, look.caps_lock);
    if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
        let (clk_text, clk_sz) = fit_text(font, &look.clock, layout.clock_size, wf - 32.0, layout.clock_size * 0.5);
        if !look.light { draw_text_fitted_centered(&mut pixmap, font, &clk_text, clk_sz, clk_sz * 0.5, cx + 2.0, layout.clock_baseline + dy + 2.0, wf - 32.0, [0, 0, 0], 0.4); }
        draw_text_fitted_centered(&mut pixmap, font, &clk_text, clk_sz, clk_sz * 0.5, cx, layout.clock_baseline + dy, wf - 32.0, text, 1.0);
    }
    if let Some(font) = font_reg {
        let (d_text, _) = fit_text(font, &look.date, layout.date_size, wf - 32.0, layout.date_size * 0.5);
        let pill_w = (measure_text(font, &d_text, layout.date_size) + 32.0).min(wf - 32.0);
        let (py, ph) = (layout.date_pill.1 + dy, layout.date_pill.3);
        fill_rounded_rect(&mut pixmap, cx - pill_w / 2.0, py, pill_w, ph, ph / 2.0, card_rgba);
        stroke_rounded_rect(&mut pixmap, cx - pill_w / 2.0, py, pill_w, ph, ph / 2.0, 1.0, card_border);
        draw_text_fitted_centered(&mut pixmap, font, &d_text, layout.date_size, layout.date_size * 0.5, cx, py + ph / 2.0 + layout.date_size * 0.35, pill_w - 16.0, dim, 1.0);
    }

    let card = (layout.card.0, layout.card.1 + dy, layout.card.2, layout.card.3);

    // Soft shadow for card
    fill_rounded_rect(&mut pixmap, card.0, card.1 + 10.0, card.2, card.3, 24.0, [0, 0, 0, 60]);
    // Card
    fill_rounded_rect(&mut pixmap, card.0, card.1, card.2, card.3, 24.0, card_rgba);
    stroke_rounded_rect(&mut pixmap, card.0, card.1, card.2, card.3, 24.0, 1.0, card_border);
    draw_line(
        &mut pixmap,
        card.0 + 24.0,
        card.1 + 1.0,
        card.0 + card.2 - 24.0,
        card.1 + 1.0,
        1.0,
        [255, 255, 255, if look.light { 90 } else { 36 }],
    );

    // Avatar
    let accent = look.accent;
    let avatar_cy = layout.avatar.1 + dy;
    let (acx, ar) = (layout.avatar.0, layout.avatar.2);
    fill_circle(&mut pixmap, acx, avatar_cy, ar * 1.14, [accent[0], accent[1], accent[2], 56]);
    fill_circle(&mut pixmap, acx, avatar_cy, ar * 1.05, [accent[0], accent[1], accent[2], 40]);
    let deep: [f32; 3] = [18.0, 32.0, 86.0];
    let dark = [
        (accent[0] as f32 * 0.45 + deep[0] * 0.55) as u8,
        (accent[1] as f32 * 0.45 + deep[1] * 0.55) as u8,
        (accent[2] as f32 * 0.45 + deep[2] * 0.55) as u8,
    ];
    let _ = &look.username;
    fill_circle(&mut pixmap, acx, avatar_cy, ar, [dark[0], dark[1], dark[2], 255]);
    if let Some(avatar_rgba) = look.avatar.as_deref() {
        draw_avatar_circle(&mut pixmap, avatar_rgba, acx, avatar_cy, ar);
    } else {
        fill_circle(&mut pixmap, acx - ar * 0.34, avatar_cy - ar * 0.42, ar * 0.34, [255, 255, 255, 52]);
        let a = ar * 0.62;
        let passes = [(ar * 0.20, [160, 210, 255, 90]), (ar * 0.13, [255, 255, 255, 255])];
        let lemniscate_pt = |t: f32| -> (f32, f32) {
            let s = t.sin();
            let c = t.cos();
            let denom = 1.0 + s * s;
            (acx + a * c / denom, avatar_cy + a * s * c / denom)
        };
        for (thickness, color) in passes {
            let mut prev = lemniscate_pt(0.0);
            for i in 1..=72 {
                let t = (i as f32 / 72.0) * std::f32::consts::TAU;
                let cur = lemniscate_pt(t);
                draw_line(&mut pixmap, prev.0, prev.1, cur.0, cur.1, thickness, color);
                prev = cur;
            }
        }

        if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
            let initial = look
                .display_name
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect::<String>())
                .unwrap_or_default();
            if !initial.is_empty() {
                let bcx = acx + ar * 0.68;
                let bcy = avatar_cy + ar * 0.68;
                let br = (ar * 0.34).max(9.0);
                fill_circle(&mut pixmap, bcx, bcy, br, [18, 32, 86, 255]);
                stroke_circle(&mut pixmap, bcx, bcy, br, 1.2, [255, 255, 255, 160]);
                let size = br * 1.05;
                draw_text_centered(&mut pixmap, font, &initial, size, bcx, bcy + size * 0.35, [255, 255, 255], 1.0);
            }
        }
    }
    stroke_circle(&mut pixmap, acx, avatar_cy, ar - 0.5, 1.2, [255, 255, 255, 110]);

    if look.live_bypass {
        let (ccx, ccardw) = (card.0 + card.2 / 2.0, card.2 - 32.0);
        if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
            draw_text_fitted_centered(&mut pixmap, font, "Welcome to Infinity Linux", layout.title_size, layout.title_size * 0.5, ccx, layout.title_baseline + dy, ccardw, text, 1.0);
            draw_text_fitted_centered(&mut pixmap, font, &format!("Live session — {}", look.display_name), layout.subtitle_size, layout.subtitle_size * 0.5, ccx, layout.subtitle_baseline + dy, ccardw, dim, 1.0);
        }
        let (bx, by, bw, bh) = (layout.enter_btn.0, layout.enter_btn.1 + dy, layout.enter_btn.2, layout.enter_btn.3);
        let press_shrink = look.press_t * 3.0;
        let btn_rect = (bx + press_shrink, by + press_shrink, bw - press_shrink * 2.0, bh - press_shrink * 2.0);
        let hover = (look.pointer.0 as f32) >= bx && (look.pointer.0 as f32) < bx + bw && (look.pointer.1 as f32) >= by && (look.pointer.1 as f32) < by + bh;
        if hover { stroke_rounded_rect(&mut pixmap, bx - 2.0, by - 2.0, bw + 4.0, bh + 4.0, 10.0, 1.0, [accent[0], accent[1], accent[2], 220]); }
        fill_rounded_rect(&mut pixmap, btn_rect.0, btn_rect.1, btn_rect.2, btn_rect.3, 8.0, if hover { [accent[0].saturating_add(25), accent[1].saturating_add(25), accent[2].saturating_add(25), 255] } else { [accent[0], accent[1], accent[2], 255] });
        if let Some(font) = font_bold.as_ref().or(font_reg.as_ref()) {
            let (label, btn_text_h) = fit_text(font, "Enter Desktop", layout.subtitle_size, bw - 48.0, 12.0);
            let tw = measure_text(font, &label, btn_text_h);
            let tcx = btn_rect.0 + btn_rect.2 / 2.0 - 10.0;
            draw_text_centered(&mut pixmap, font, &label, btn_text_h, tcx, btn_rect.1 + btn_rect.3 / 2.0 + btn_text_h * 0.35, [10, 12, 18], 1.0);
            let (ax, ay) = (tcx + tw / 2.0 + 12.0, btn_rect.1 + btn_rect.3 / 2.0);
            for (dx, dy) in [(0.0, 0.0), (1.0, -4.0), (1.0, 4.0)] { draw_line(&mut pixmap, ax - 6.0 + (if dx == 0.0 {0.0} else {12.0}), ay, ax + 6.0 - (if dx==0.0 {0.0} else {5.0}), ay + dy, 2.0, [10, 12, 18, 255]); }
        }
        let mut render_msg = |text: &str, y: f32, col: [u8; 3]| if let Some(f) = font_reg { draw_text_fitted_centered(&mut pixmap, f, text, 13.0, 10.0, ccx, y, ccardw, col, 1.0); };
        if let Some(err) = look.error.as_deref() { render_msg(err, layout.msg_baseline + dy, [error_col[0], error_col[1], error_col[2]]); }
        else if let Some(not) = look.notice.as_deref() { render_msg(not, layout.msg_baseline + dy, accent); }
        let hint = if look.success_t > 0.0 { "Welcome to your desktop" } else { "Live session — no password needed." };
        let h_y = layout.hint_baseline + dy;
        let lines = wrap_text(font_reg.as_ref().unwrap(), hint, 12.0, ccardw, 2);
        for (i, line) in lines.iter().enumerate().rev() { render_msg(line, h_y - (lines.len() - 1 - i) as f32 * 15.0, faint); }
    } else {
        if let Some(font) = font_reg {
            draw_text_fitted_centered(&mut pixmap, font, &look.display_name, layout.user_size, layout.user_size * 0.5, cx, layout.user_baseline + dy, card.2 - 32.0, text, 1.0);
        }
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
                text.chars().rev().take(28).collect::<Vec<char>>().into_iter().rev().collect()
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
        if eye_hover { fill_rounded_rect(&mut pixmap, layout.eye.0, eye_y, layout.eye.2, layout.eye.3, 6.0, [faint[0], faint[1], faint[2], 60]); }
        let (eye_cx, eye_cy) = (layout.eye.0 + layout.eye.2 / 2.0, eye_y + layout.eye.3 / 2.0);
        stroke_circle(&mut pixmap, eye_cx, eye_cy, 7.0, 1.8, [dim[0], dim[1], dim[2], 255]);
        fill_circle(&mut pixmap, eye_cx, eye_cy, 2.8, [dim[0], dim[1], dim[2], 255]);
        if !look.show_password { draw_line(&mut pixmap, eye_cx - 6.0, eye_cy - 6.0, eye_cx + 6.0, eye_cy + 6.0, 1.8, [dim[0], dim[1], dim[2], 255]); }

        if let Some(cb) = layout.caps_baseline {
            if let Some(font) = font_reg.as_ref() {
                let (l, c) = if look.light { ([254, 243, 199, 255], [146, 64, 14]) } else { ([69, 26, 3, 220], [252, 211, 77]) };
                let tw = measure_text(font, "Caps Lock is on", 12.5);
                let (w, h) = (tw + 24.0, 20.0);
                let card = layout.card;
                let center_x = card.0 + card.2 / 2.0;
                fill_rounded_rect(&mut pixmap, center_x - w / 2.0, cb + dy - 15.0, w, h, 10.0, l);
                draw_text_centered(&mut pixmap, font, "Caps Lock is on", 12.5, center_x, cb + dy - 15.0 + h / 2.0 + 4.0, c, 1.0);
            }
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

        if let Some(font) = font_reg {
            if let Some(err) = look.error.as_deref() { draw_text_fitted_centered(&mut pixmap, font, err, 13.0, 10.0, cx, layout.msg_baseline + dy, card.2 - 32.0, [error_col[0], error_col[1], error_col[2]], 1.0); }
            else if let Some(not) = look.notice.as_deref() { draw_text_fitted_centered(&mut pixmap, font, not, 13.0, 10.0, cx, layout.msg_baseline + dy, card.2 - 32.0, accent, 1.0); }
            let hint = if look.success_t > 0.0 { "Welcome" } else if look.busy { "Checking..." } else if look.login_mode { "Press Enter to sign in" } else { "Press Enter to unlock" };
            draw_text_fitted_centered(&mut pixmap, font, hint, 12.0, 10.0, cx, layout.hint_baseline + dy, card.2 - 32.0, faint, 1.0);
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
    caps_lock: bool,
    xkb: Option<xkb::Keyboard>,
    repeat_rate: u32,
    repeat_delay_ms: u32,
    held: Option<(u32, std::time::Instant)>,
    mods_depressed: u32,
    mods_locked: u32,
    password: String,
    error: Option<String>,
    busy: bool,
    auth_tx: Sender<Result<bool, String>>,
    auth_rx: Receiver<Result<bool, String>>,
    username: String,
    display_name: String,
    avatar: Option<std::sync::Arc<Vec<u8>>>,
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

}

fn delete_word(s: &mut String) {
    *s = s.trim_end().to_string();
    let end = s.rfind(|c: char| c == ' ').map(|i| i + 1).unwrap_or(0);
    s.truncate(end);
    *s = s.trim_end().to_string();
}

impl State {
    fn apply_outcome(&mut self, outcome: xkb::KeyOutcome, _raw: u32) -> bool {
        if self.unlocked { return false; }
        match outcome {
            xkb::KeyOutcome::Text(s) => {
                if self.live_bypass { return false; }
                for ch in s.chars() {
                    if self.password.chars().count() < 128 { self.password.push(ch); }
                }
                self.error = None; self.notice = None; self.dirty = true; true
            }
            xkb::KeyOutcome::Action(action) => match action {
                xkb::Action::Backspace | xkb::Action::DeleteWord => {
                if self.live_bypass { return false; }
                match action {
                    xkb::Action::Backspace => { self.password.pop(); },
                    xkb::Action::DeleteWord => delete_word(&mut self.password),
                    _ => unreachable!(),
                };
                self.error = None; self.notice = None; self.dirty = true; true
            }
            xkb::Action::ClearAll => {
                if self.live_bypass { return false; }
                self.password.clear(); self.error = None; self.notice = None; self.dirty = true; false
            }
                xkb::Action::Escape => {
                    if self.power_open { self.power_open = false; self.power_sel = None; }
                    else { self.password.clear(); self.error = None; self.notice = None; self.show_password = false; }
                    self.dirty = true; false
                }
                xkb::Action::Up | xkb::Action::Down => {
                    if self.power_open {
                        self.power_sel = Some(match (action, self.power_sel) {
                            (xkb::Action::Up, None) => 3, (xkb::Action::Up, Some(i)) => (i + 3) % 4,
                            (xkb::Action::Down, None) => 0, (xkb::Action::Down, Some(i)) => (i + 1) % 4,
                            _ => 0
                        });
                        self.dirty = true;
                    }
                    false
                }
                xkb::Action::Submit => {
                    if self.power_open { if let Some(idx) = self.power_sel { self.activate_power(idx); } else { self.power_open = false; } }
                    else { self.submit(); }
                    false
                }
            },
            xkb::KeyOutcome::None => false,
        }
    }

    fn key_pressed(&mut self, raw: u32) {
        if self.unlocked || self.success_at.is_some() { return; }
        let outcome = if let Some(ref mut x) = self.xkb { x.key(raw) } else { self.fallback_key(raw) };
        let repeatable = self.apply_outcome(outcome, raw);
        let xkb_repeats = self.xkb.as_ref().map_or(repeatable, |x| x.key_repeats(raw));
        if repeatable && xkb_repeats && self.repeat_rate > 0 && self.repeat_delay_ms > 0 {
            self.held = Some((raw, std::time::Instant::now() + std::time::Duration::from_millis(self.repeat_delay_ms as u64)));
        } else { self.held = None; }
    }

    fn key_released(&mut self, raw: u32) { if self.held.as_ref().map_or(false, |h| h.0 == raw) { self.held = None; } }

    fn process_repeat(&mut self) {
        let (raw, deadline) = match self.held { Some(h) => h, None => return };
        if self.repeat_rate == 0 { self.held = None; return; }
        if std::time::Instant::now() >= deadline {
            let outcome = if let Some(ref mut x) = self.xkb { x.key(raw) } else { self.fallback_key(raw) };
            if !self.apply_outcome(outcome, raw) { self.held = None; }
            else { self.held = Some((raw, std::time::Instant::now() + std::time::Duration::from_millis(1000 / self.repeat_rate as u64))); }
        }
    }

    fn fallback_key(&mut self, raw_key: u32) -> xkb::KeyOutcome {
        let code = raw_key.saturating_sub(8);
        if code == 1 { return xkb::KeyOutcome::Action(xkb::Action::Escape); }
        if self.power_open {
            match code {
                103 => return xkb::KeyOutcome::Action(xkb::Action::Up),
                108 => return xkb::KeyOutcome::Action(xkb::Action::Down),
                28 | 96 => return xkb::KeyOutcome::Action(xkb::Action::Submit),
                _ => {}
            }
        }
        match code {
            28 | 96 => xkb::KeyOutcome::Action(xkb::Action::Submit),
            _ if self.live_bypass => xkb::KeyOutcome::None,
            _ if (self.mods_depressed & 4) != 0 => match code {
                22 => xkb::KeyOutcome::Action(xkb::Action::ClearAll),
                17 => xkb::KeyOutcome::Action(xkb::Action::DeleteWord),
                _ => xkb::KeyOutcome::None,
            },
            _ if (self.mods_depressed & 8) != 0 => xkb::KeyOutcome::None,
            14 => xkb::KeyOutcome::Action(xkb::Action::Backspace),
            _ => match key_char(code, self.shift, self.caps_lock) {
                Some(c) => xkb::KeyOutcome::Text(c.to_string()),
                None => xkb::KeyOutcome::None,
            },
        }
    }
    fn repeat_deadline(&self) -> Option<std::time::Instant> {
        self.held.map(|(_, instant)| instant)
    }
}

fn key_char(code: u32, shift: bool, caps: bool) -> Option<char> {
    let is_alpha = (16..=25).contains(&code) || (30..=38).contains(&code) || (44..=50).contains(&code);
    let shift_state = if is_alpha { shift ^ caps } else { shift };
    let pair = match code {
        2 => ('1', '!'), 3 => ('2', '@'), 4 => ('3', '#'), 5 => ('4', '$'), 6 => ('5', '%'), 7 => ('6', '^'), 8 => ('7', '&'), 9 => ('8', '*'), 10 => ('9', '('), 11 => ('0', ')'), 12 => ('-', '_'), 13 => ('=', '+'),
        16 => ('q', 'Q'), 17 => ('w', 'W'), 18 => ('e', 'E'), 19 => ('r', 'R'), 20 => ('t', 'T'), 21 => ('y', 'Y'), 22 => ('u', 'U'), 23 => ('i', 'I'), 24 => ('o', 'O'), 25 => ('p', 'P'), 26 => ('[', '{'), 27 => (']', '}'),
        30 => ('a', 'A'), 31 => ('s', 'S'), 32 => ('d', 'D'), 33 => ('f', 'F'), 34 => ('g', 'G'), 35 => ('h', 'H'), 36 => ('j', 'J'), 37 => ('k', 'K'), 38 => ('l', 'L'), 39 => (';', ':'), 40 => ('\'', '"'), 41 => ('`', '~'), 43 => ('\\', '|'),
        44 => ('z', 'Z'), 45 => ('x', 'X'), 46 => ('c', 'C'), 47 => ('v', 'V'), 48 => ('b', 'B'), 49 => ('n', 'N'), 50 => ('m', 'M'), 51 => (',', '<'), 52 => ('.', '>'), 53 => ('/', '?'), 57 => (' ', ' '),
        83 => ('.', '.'), 78 => ('+', '+'), 74 => ('-', '-'), 55 => ('*', '*'), 98 => ('/', '/'),
        71 => ('7', '7'), 72 => ('8', '8'), 73 => ('9', '9'), 75 => ('4', '4'), 76 => ('5', '5'), 77 => ('6', '6'), 79 => ('1', '1'), 80 => ('2', '2'), 81 => ('3', '3'), 82 => ('0', '0'),
        _ => return None,
    };
    Some(if shift_state { pair.1 } else { pair.0 })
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
        display_name: state.display_name.clone(),
        avatar: state.avatar.clone(),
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
        caps_lock: state.caps_lock,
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
                    let layout = login_layout(w, h, 0.0, state.live_bypass, state.caps_lock);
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
                        } else if state.login_mode && state.live_bypass && point_in(px, py, layout.enter_btn) {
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
                        let layout = login_layout(w, h, 0.0, state.live_bypass, state.caps_lock);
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

                        if state.login_mode && state.live_bypass && point_in(px, py, layout.enter_btn) {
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
    fn event(state: &mut Self, _kbd: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_keyboard::Event;
        match event {
            Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } if size > 0 => {
                let addr = unsafe { libc::mmap(std::ptr::null_mut(), size as usize, libc::PROT_READ, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
                if addr != libc::MAP_FAILED {
                    let slice = unsafe { std::slice::from_raw_parts(addr as *const u8, size as usize) };
                    let end = slice.iter().position(|&b| b == 0).unwrap_or(size as usize);
                    let s = String::from_utf8_lossy(&slice[..end]).to_string();
                    state.xkb = xkb::Keyboard::from_keymap_string(&s);
                    if state.xkb.is_some() { log("keyboard: keymap loaded"); } else { log("keyboard: fallback US table"); }
                    unsafe { libc::munmap(addr, size as usize); }
                }
            }
            Event::Enter { .. } => {}
            Event::Leave { .. } => { state.held = None; state.xkb.as_mut().map(|k| k.reset_compose()); }
            Event::Key { key, state: WEnum::Value(s), .. } => match s {
                wl_keyboard::KeyState::Pressed => state.key_pressed(key),
                wl_keyboard::KeyState::Released => state.key_released(key),
                _ => {},
            },
            Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                state.mods_depressed = mods_depressed;
                state.mods_locked = mods_locked;
                let old_caps = state.caps_lock;
                if let Some(xkb) = &mut state.xkb {
                    xkb.update_modifiers(mods_depressed, mods_latched, mods_locked, group);
                    state.caps_lock = xkb.caps_lock();
                } else {
                    state.caps_lock = (mods_locked & 2) != 0;
                }
                state.shift = (mods_depressed & 1) != 0;
                if old_caps != state.caps_lock { state.dirty = true; }
            }
            Event::RepeatInfo { rate, delay } => { 
                state.repeat_rate = rate.max(0) as u32; 
                state.repeat_delay_ms = delay.max(0) as u32; 
            }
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
    // Live/slideshow/colour have no still of their own: use the poster frame
    // Settings extracted (never decode video on the lock screen).
    if prefs.wallpaper.starts_with("live:")
        || prefs.wallpaper.starts_with("slideshow:")
        || prefs.wallpaper.starts_with("color:")
    {
        return (!prefs.wallpaper_poster.is_empty()
            && std::path::Path::new(&prefs.wallpaper_poster).is_file())
        .then(|| prefs.wallpaper_poster.clone());
    }
    if let Some(path) = prefs.wallpaper.strip_prefix("image:") {
        let expanded = match path.strip_prefix("~/") {
            Some(rest) => format!("{home}/{rest}"),
            None => path.to_string(),
        };
        if !expanded.is_empty() && std::path::Path::new(&expanded).is_file() {
            return Some(expanded);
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
    let identity = system::user_identity();
    let display_name = if identity.username == username {
        identity.display_name
    } else {
        username.clone()
    };
    let avatar = if identity.username == username {
        identity.avatar_path.as_deref().and_then(load_avatar_rgba)
    } else {
        None
    };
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
        display_name,
        avatar,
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
        caps_lock: false,
        xkb: None,
        repeat_rate: 25,
        repeat_delay_ms: 400,
        held: None,
        mods_depressed: 0,
        mods_locked: 0,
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
        state.process_repeat();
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
            let deadline = state.repeat_deadline().map(|t| t.saturating_duration_since(std::time::Instant::now()).as_millis() as i32).unwrap_or(timeout_ms);
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms.min(deadline).max(1)) };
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

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn test_login_layout_all_resolutions() {
        let resolutions = [
            (640, 480),
            (800, 600),
            (1024, 600),
            (1280, 720),
            (1366, 768),
            (1920, 1080),
            (2560, 1440),
            (3440, 1440),
            (480, 800),
        ];

        for &(w, h) in &resolutions {
            for &live_bypass in &[false, true] {
                for &caps_lock in &[false, true] {
                    let layout = login_layout(w, h, 0.0, live_bypass, caps_lock);
                    let ctx = format!("res: {}x{}, live: {}, caps: {}", w, h, live_bypass, caps_lock);

                    // Card center x within 2px of w/2 when shake_dx == 0
                    let card_cx = layout.card.0 + layout.card.2 / 2.0;
                    assert!(
                        (card_cx - w as f32 / 2.0).abs() <= 2.0,
                        "card center x ({}) near w/2 ({}) [{}]",
                        card_cx,
                        w as f32 / 2.0,
                        ctx
                    );

                    // At 1920x1080 specific bounds
                    if w == 1920 && h == 1080 {
                        let card_bottom = layout.card.1 + layout.card.3;
                        assert!(
                            card_bottom > 0.55 * h as f32,
                            "card bottom ({}) > 0.55*h ({}) [{}]",
                            card_bottom,
                            0.55 * h as f32,
                            ctx
                        );
                        assert!(
                            layout.clock_baseline > 0.08 * h as f32,
                            "clock baseline ({}) > 0.08*h ({}) [{}]",
                            layout.clock_baseline,
                            0.08 * h as f32,
                            ctx
                        );
                    }

                    // 1. Card on-screen
                    assert!(layout.card.0 >= 0.0, "card.x >= 0 ({})", ctx);
                    assert!(layout.card.1 >= 0.0, "card.y >= 0 ({})", ctx);
                    assert!(
                        layout.card.0 + layout.card.2 <= w as f32 + 0.1,
                        "card right <= w ({})",
                        ctx
                    );
                    assert!(
                        layout.card.1 + layout.card.3 <= h as f32 + 0.1,
                        "card bottom <= h ({})",
                        ctx
                    );

                    // 2. Date pill bottom <= card top
                    let date_pill_bottom = layout.date_pill.1 + layout.date_pill.3;
                    assert!(
                        date_pill_bottom <= layout.card.1,
                        "date pill bottom ({}) <= card top ({}) [{}]",
                        date_pill_bottom,
                        layout.card.1,
                        ctx
                    );

                    // 3. Clock baseline > 0 and clock top >= 0
                    assert!(layout.clock_baseline > 0.0, "clock_baseline > 0 ({})", ctx);
                    let clock_top = layout.clock_baseline - layout.clock_size;
                    assert!(clock_top >= 0.0, "clock top >= 0 ({})", ctx);

                    // 4. Avatar inside card
                    let (acx, acy, ar) = layout.avatar;
                    assert!(acx - ar >= layout.card.0, "avatar left in card ({})", ctx);
                    assert!(acx + ar <= layout.card.0 + layout.card.2, "avatar right in card ({})", ctx);
                    assert!(acy - ar >= layout.card.1, "avatar top in card ({})", ctx);
                    assert!(acy + ar <= layout.card.1 + layout.card.3, "avatar bottom in card ({})", ctx);

                    // 5. Vertical ordering
                    if live_bypass {
                        assert!(
                            layout.title_baseline < layout.subtitle_baseline,
                            "title < subtitle ({})",
                            ctx
                        );
                        assert!(
                            layout.subtitle_baseline < layout.enter_btn.1,
                            "subtitle < enter_btn top ({})",
                            ctx
                        );
                    } else {
                        assert!(
                            layout.user_baseline < layout.pw_box.1,
                            "user_baseline < pw_box top ({})",
                            ctx
                        );
                        let pw_bottom = layout.pw_box.1 + layout.pw_box.3;
                        if caps_lock {
                            assert!(layout.caps_baseline.is_some(), "caps_baseline Some ({})", ctx);
                            let cb = layout.caps_baseline.unwrap();
                            assert!(pw_bottom <= cb, "pw_box bottom <= caps ({})", ctx);
                            assert!(cb <= layout.submit.1, "caps <= submit top ({})", ctx);
                        } else {
                            assert!(layout.caps_baseline.is_none(), "caps_baseline None ({})", ctx);
                            assert!(pw_bottom <= layout.submit.1, "pw_box bottom <= submit top ({})", ctx);
                        }
                    }

                    // 6. Msg & Hint inside card below button
                    let btn_bottom = if live_bypass {
                        layout.enter_btn.1 + layout.enter_btn.3
                    } else {
                        layout.submit.1 + layout.submit.3
                    };
                    assert!(
                        layout.msg_baseline > btn_bottom,
                        "msg_baseline > btn_bottom ({})",
                        ctx
                    );
                    assert!(
                        layout.hint_baseline > layout.msg_baseline,
                        "hint_baseline > msg_baseline ({})",
                        ctx
                    );
                    assert!(
                        layout.hint_baseline < layout.card.1 + layout.card.3,
                        "hint_baseline < card bottom ({})",
                        ctx
                    );

                    // 7. Buttons horizontally inside card
                    assert!(
                        layout.pw_box.0 >= layout.card.0
                            && layout.pw_box.0 + layout.pw_box.2 <= layout.card.0 + layout.card.2,
                        "pw_box inside card horizontal ({})",
                        ctx
                    );
                    assert!(
                        layout.submit.0 >= layout.card.0
                            && layout.submit.0 + layout.submit.2 <= layout.card.0 + layout.card.2,
                        "submit inside card horizontal ({})",
                        ctx
                    );
                    assert!(
                        layout.enter_btn.0 >= layout.card.0
                            && layout.enter_btn.0 + layout.enter_btn.2 <= layout.card.0 + layout.card.2,
                        "enter_btn inside card horizontal ({})",
                        ctx
                    );

                    // 8. Power circle on-screen and non-overlapping card
                    let (pcx, pcy, pr) = layout.power;
                    assert!(pcx - pr >= 0.0 && pcx + pr <= w as f32, "power circle x on-screen ({})", ctx);
                    assert!(pcy - pr >= 0.0 && pcy + pr <= h as f32, "power circle y on-screen ({})", ctx);
                    let card_right = layout.card.0 + layout.card.2;
                    let card_bottom = layout.card.1 + layout.card.3;
                    let no_overlap = card_right < (pcx - pr) || card_bottom < (pcy - pr);
                    assert!(no_overlap, "power circle does not overlap card ({})", ctx);

                    // 9. Power menu on-screen & rows ordered inside menu
                    let (pmx, pmy, pmw, pmh) = layout.power_menu;
                    assert!(pmx >= 0.0 && pmx + pmw <= w as f32, "power_menu x on-screen ({})", ctx);
                    assert!(pmy >= 0.0 && pmy + pmh <= h as f32, "power_menu y on-screen ({})", ctx);

                    let rows = [
                        layout.sleep_row,
                        layout.lock_row,
                        layout.restart_row,
                        layout.shutdown_row,
                    ];
                    for (idx, r) in rows.iter().enumerate() {
                        assert!(r.0 >= pmx, "row {} x >= menu x ({})", idx, ctx);
                        assert!(r.0 + r.2 <= pmx + pmw, "row {} right <= menu right ({})", idx, ctx);
                        assert!(r.1 >= pmy, "row {} y >= menu y ({})", idx, ctx);
                        assert!(r.1 + r.3 <= pmy + pmh, "row {} bottom <= menu bottom ({})", idx, ctx);
                    }
                    assert!(layout.sleep_row.1 < layout.lock_row.1, "sleep < lock ({})", ctx);
                    assert!(layout.lock_row.1 < layout.restart_row.1, "lock < restart ({})", ctx);
                    assert!(layout.restart_row.1 < layout.shutdown_row.1, "restart < shutdown ({})", ctx);
                }
            }
        }
    }
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;
    #[test]
    fn test_delete_word() {
        let mut s = "hello world  ".to_string();
        delete_word(&mut s);
        assert_eq!(s, "hello");
    }
    #[test]
    fn test_caps_shift_logic() {
        assert_eq!(key_char(30, false, true), Some('A'));
        assert_eq!(key_char(30, true, true), Some('a'));
        assert_eq!(key_char(2, true, false), Some('!'));
        assert_eq!(key_char(2, true, true), Some('!'));
    }
}
