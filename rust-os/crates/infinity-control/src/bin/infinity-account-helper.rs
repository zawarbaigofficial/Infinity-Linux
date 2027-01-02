// SPDX-License-Identifier: GPL-3.0-or-later

use libc::{c_char, c_int, c_void};
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const EXIT_USAGE: i32 = 2;
const EXIT_NOT_AUTHORIZED: i32 = 3;
const EXIT_OLD_PASSWORD: i32 = 4;
const EXIT_LOCKED: i32 = 5;
const EXIT_INVALID: i32 = 6;
const EXIT_FAILED: i32 = 7;

const MAX_STDIN_BYTES: u64 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    ChangePassword,
    SetDisplayName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ShadowStatus {
    HashedPassword,
    NoPassword,
    Locked,
    Unusable,
}

fn fail(token: &str, code: i32) -> ! {
    eprintln!("{token}");
    std::process::exit(code);
}

fn parse_mode() -> Mode {
    let mut args = std::env::args().skip(1);
    let mode_str = match (args.next(), args.next()) {
        (Some(m), None) => m,
        _ => {
            eprintln!("usage: infinity-account-helper <change-password|set-display-name>");
            std::process::exit(EXIT_USAGE);
        }
    };
    match mode_str.as_str() {
        "change-password" => Mode::ChangePassword,
        "set-display-name" => Mode::SetDisplayName,
        _ => {
            eprintln!("usage: infinity-account-helper <change-password|set-display-name>");
            std::process::exit(EXIT_USAGE);
        }
    }
}

fn is_valid_username(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn resolve_caller_username(expected_uid: u32) -> Option<String> {
    let content = fs::read_to_string("/etc/passwd").ok()?;
    for line in content.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split(':');
        let name = fields.next()?;
        let _pw = fields.next()?;
        let uid_str = fields.next()?;
        let _gid = fields.next()?;
        let _gecos = fields.next()?;
        let _home = fields.next()?;
        let _shell = fields.next()?;
        if let Ok(uid) = uid_str.trim().parse::<u32>() {
            if uid == expected_uid && is_valid_username(name) {
                return Some(name.to_string());
            }
        }
    }
    None
}

fn authorize_caller() -> String {
    let euid = unsafe { libc::geteuid() };
    if euid != 0 {
        fail("ERR_NOT_AUTHORIZED", EXIT_NOT_AUTHORIZED);
    }
    let pkexec_uid_raw = match std::env::var("PKEXEC_UID") {
        Ok(v) => v,
        Err(_) => fail("ERR_NOT_AUTHORIZED", EXIT_NOT_AUTHORIZED),
    };
    let caller_uid: u32 = match pkexec_uid_raw.trim().parse() {
        Ok(u) if u >= 1000 => u,
        _ => fail("ERR_NOT_AUTHORIZED", EXIT_NOT_AUTHORIZED),
    };
    match resolve_caller_username(caller_uid) {
        Some(user) => user,
        None => fail("ERR_NOT_AUTHORIZED", EXIT_NOT_AUTHORIZED),
    }
}

fn read_stdin_capped() -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = io::stdin().take(MAX_STDIN_BYTES).read_to_end(&mut buf);
    buf
}

fn classify_shadow_field(field: &str) -> ShadowStatus {
    if field.starts_with('$') {
        ShadowStatus::HashedPassword
    } else if field.is_empty() || field == "x" || field == "NP" {
        ShadowStatus::NoPassword
    } else if field.starts_with('!') || field.starts_with('*') {
        ShadowStatus::Locked
    } else {
        ShadowStatus::Unusable
    }
}

fn read_shadow_status(username: &str) -> Result<ShadowStatus, ()> {
    let mut content = fs::read_to_string("/etc/shadow").map_err(|_| ())?;
    let mut found: Option<ShadowStatus> = None;
    for line in content.lines() {
        let mut parts = line.split(':');
        let Some(user) = parts.next() else {
            continue;
        };
        if user == username {
            let field2 = parts.next().unwrap_or("");
            found = Some(classify_shadow_field(field2));
            break;
        }
    }
    unsafe {
        let ptr = content.as_mut_vec().as_mut_ptr();
        let len = content.as_mut_vec().len();
        std::ptr::write_bytes(ptr, 0, len);
    }
    found.ok_or(())
}

fn validate_new_password(pw: &str) -> bool {
    let len = pw.chars().count();
    if !(8..=256).contains(&len) {
        return false;
    }
    !pw.chars().any(|c| c == '\0' || c == '\r' || c == '\n')
}

fn sanitize_display_name(raw: &str) -> Option<String> {
    let trimmed_end = raw.trim_end_matches(['\r', '\n']);
    let name = trimmed_end.trim();
    let len = name.chars().count();
    if !(1..=64).contains(&len) {
        return None;
    }
    if name.chars().any(|c| c.is_control() || c == ':' || c == ',') {
        return None;
    }
    Some(name.to_string())
}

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

    pub fn authenticate(user: &str, password: &str) -> Result<bool, ()> {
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
                return Err(());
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
                return Err(());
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
                return Err(());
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
                Err(())
            };
            end(handle, auth_rc);
            libc::dlclose(lib);
            result
        }
    }
}

fn run_chpasswd(username: &str, new_password: &str) -> Result<(), ()> {
    let bin_path = if Path::new("/usr/sbin/chpasswd").exists() {
        "/usr/sbin/chpasswd"
    } else {
        "/usr/bin/chpasswd"
    };
    let mut child = Command::new(bin_path)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ())?;

    let mut payload = format!("{username}:{new_password}\n").into_bytes();
    let write_res = if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&payload)
    } else {
        Err(io::Error::other("missing stdin"))
    };
    payload.fill(0);
    write_res.map_err(|_| ())?;

    let status = child.wait().map_err(|_| ())?;
    if status.success() {
        Ok(())
    } else {
        Err(())
    }
}

fn handle_change_password(username: &str) -> ! {
    let mut buf = read_stdin_capped();
    let mut nul_idx: Option<usize> = None;
    let mut nul_count: usize = 0;
    for (i, &b) in buf.iter().enumerate() {
        if b == 0 {
            nul_count += 1;
            nul_idx = Some(i);
        }
    }
    if nul_count != 1 {
        buf.fill(0);
        fail("ERR_INVALID", EXIT_INVALID);
    }
    let split_at = nul_idx.unwrap_or(0);
    let old_slice = &buf[..split_at];
    let new_slice = &buf[split_at + 1..];

    let Ok(new_str) = std::str::from_utf8(new_slice) else {
        buf.fill(0);
        fail("ERR_INVALID", EXIT_INVALID);
    };
    if !validate_new_password(new_str) {
        buf.fill(0);
        fail("ERR_INVALID", EXIT_INVALID);
    }

    let status = match read_shadow_status(username) {
        Ok(s) => s,
        Err(()) => {
            buf.fill(0);
            fail("ERR_FAILED", EXIT_FAILED);
        }
    };

    match status {
        ShadowStatus::HashedPassword => {
            let Ok(old_str) = std::str::from_utf8(old_slice) else {
                buf.fill(0);
                fail("ERR_OLD_PASSWORD", EXIT_OLD_PASSWORD);
            };
            if old_str.is_empty() {
                buf.fill(0);
                fail("ERR_OLD_PASSWORD", EXIT_OLD_PASSWORD);
            }
            match pam::authenticate(username, old_str) {
                Ok(true) => {}
                Ok(false) => {
                    buf.fill(0);
                    fail("ERR_OLD_PASSWORD", EXIT_OLD_PASSWORD);
                }
                Err(()) => {
                    buf.fill(0);
                    fail("ERR_OLD_PASSWORD", EXIT_OLD_PASSWORD);
                }
            }
        }
        ShadowStatus::NoPassword => {}
        ShadowStatus::Locked => {
            buf.fill(0);
            fail("ERR_LOCKED", EXIT_LOCKED);
        }
        ShadowStatus::Unusable => {
            buf.fill(0);
            fail("ERR_FAILED", EXIT_FAILED);
        }
    }

    let res = run_chpasswd(username, new_str);
    buf.fill(0);
    match res {
        Ok(()) => std::process::exit(0),
        Err(()) => fail("ERR_FAILED", EXIT_FAILED),
    }
}

fn handle_set_display_name(username: &str) -> ! {
    let mut buf = read_stdin_capped();
    let Ok(raw_str) = std::str::from_utf8(&buf) else {
        buf.fill(0);
        fail("ERR_INVALID", EXIT_INVALID);
    };
    let Some(clean_name) = sanitize_display_name(raw_str) else {
        buf.fill(0);
        fail("ERR_INVALID", EXIT_INVALID);
    };
    buf.fill(0);

    let status = Command::new("/usr/bin/chfn")
        .env_clear()
        .args(["-f", &clean_name, username])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    match status {
        Ok(s) if s.success() => std::process::exit(0),
        _ => fail("ERR_FAILED", EXIT_FAILED),
    }
}

fn main() {
    let mode = parse_mode();
    let username = authorize_caller();
    match mode {
        Mode::ChangePassword => handle_change_password(&username),
        Mode::SetDisplayName => handle_set_display_name(&username),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_new_password() {
        assert!(!validate_new_password("short7"));
        assert!(validate_new_password("12345678"));
        assert!(validate_new_password(&"a".repeat(256)));
        assert!(!validate_new_password(&"a".repeat(257)));
        assert!(!validate_new_password("validpass\n"));
        assert!(!validate_new_password("validpass\r"));
        assert!(!validate_new_password("valid\0pass"));
    }

    #[test]
    fn test_sanitize_display_name() {
        assert_eq!(
            sanitize_display_name("  Alice Example \n"),
            Some("Alice Example".to_string())
        );
        assert_eq!(sanitize_display_name("   \n"), None);
        assert_eq!(sanitize_display_name(&"x".repeat(65)), None);
        assert_eq!(sanitize_display_name("Bad:Colon"), None);
        assert_eq!(sanitize_display_name("Bad,Comma"), None);
        assert_eq!(sanitize_display_name("Bad\tTab"), None);
    }

    #[test]
    fn test_classify_shadow_field() {
        assert_eq!(
            classify_shadow_field("$6$rounds=5000$salt$hash"),
            ShadowStatus::HashedPassword
        );
        assert_eq!(classify_shadow_field(""), ShadowStatus::NoPassword);
        assert_eq!(classify_shadow_field("x"), ShadowStatus::NoPassword);
        assert_eq!(classify_shadow_field("NP"), ShadowStatus::NoPassword);
        assert_eq!(
            classify_shadow_field("!$6$salt$hash"),
            ShadowStatus::Locked
        );
        assert_eq!(classify_shadow_field("*"), ShadowStatus::Locked);
        assert_eq!(classify_shadow_field("!locked"), ShadowStatus::Locked);
    }
}
