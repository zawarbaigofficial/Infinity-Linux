// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
#![allow(float_literal_f32_fallback)]
//! Real Wi-Fi, Ethernet and NetworkManager state for the desktop shell.
//!
//! Every scan parses `nmcli`'s escaped terse output correctly, so SSIDs with
//! spaces or colons work. Commands run on background threads.
//!
//! Scanning has two modes:
//!   * periodic refresh (`force_rescan = false`): read NetworkManager's cached
//!     list. This is fast and never blocks on a new radio scan.
//!   * explicit refresh (`force_rescan = true`): ask NetworkManager to rescan
//!     first. The UI throttles this so it does not spam the radio.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

impl WifiNetwork {
    pub fn secured(&self) -> bool {
        !self.security.is_empty() && self.security != "--"
    }

    pub fn is_open(&self) -> bool {
        self.security == "--" || self.security.is_empty()
    }

    pub fn is_enterprise(&self) -> bool {
        self.security.contains("802.1X")
    }

    pub fn is_wep(&self) -> bool {
        self.security.contains("WEP") && !self.security.contains("WPA")
    }

    pub fn security_label(&self) -> String {
        if self.is_open() {
            "Open".to_string()
        } else if self.is_enterprise() {
            "Enterprise (802.1X)".to_string()
        } else if self.is_wep() {
            "WEP".to_string()
        } else if self.security.contains("WPA3") && self.security.contains("WPA2") {
            "WPA2/WPA3".to_string()
        } else if self.security.contains("WPA3") {
            "WPA3".to_string()
        } else if self.security.contains("WPA2") || self.security.contains("WPA1") {
            "WPA/WPA2".to_string()
        } else {
            self.security.clone()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NetworkSnapshot {
    pub available: bool,
    pub connected_ssid: Option<String>,
    pub connected_device: Option<String>,
    pub connected_wired: Option<String>,
    pub has_wifi: bool,
    pub wifi_device: Option<String>,
    pub wifi_enabled: bool,
    pub networks: Vec<WifiNetwork>,
    pub error: Option<String>,
    pub saved_ssids: Vec<String>,
    pub connected_wired_device: Option<String>,
}

impl NetworkSnapshot {
    pub fn is_saved(&self, ssid: &str) -> bool {
        self.saved_ssids.contains(&ssid.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub has_wifi: bool,
    pub wifi_device: Option<String>,
    pub connected_device: Option<String>,
    pub connected_ssid_profile: Option<String>,
    pub connected_wired: Option<String>,
    pub connected_wired_device: Option<String>,
}

fn run_nmcli_timeout(timeout_secs: u64, args: &[&str]) -> Result<String, String> {
    let output = Command::new("timeout")
        .arg(timeout_secs.to_string())
        .arg("nmcli")
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|err| format!("nmcli not available: {err}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !err.is_empty() { err } else { out };
        return Err(if msg.is_empty() {
            "NetworkManager is not running".to_string()
        } else {
            msg
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn run_nmcli(args: &[&str]) -> Result<String, String> {
    run_nmcli_timeout(12, args)
}

/// Split nmcli terse output on unescaped ':' and unescape `\:` and `\\`.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            ':' => {
                fields.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    fields.push(cur);
    fields
}

pub fn parse_wifi_list(text: &str) -> (Vec<WifiNetwork>, Option<String>) {
    let mut networks: Vec<WifiNetwork> = Vec::new();
    let mut active_ssid: Option<String> = None;
    for line in text.lines() {
        let f = split_terse(line);
        let ssid = f.get(1).cloned().unwrap_or_default();
        let signal = f
            .get(2)
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let security = f
            .get(3)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if ssid.is_empty() || ssid == "--" {
            continue;
        }
        if f.first().map(String::as_str) == Some("yes") {
            active_ssid = Some(ssid.clone());
        }
        if let Some(existing) = networks.iter_mut().find(|n| n.ssid == ssid) {
            if signal > existing.signal {
                existing.signal = signal;
                existing.security = security;
            }
        } else {
            networks.push(WifiNetwork {
                ssid,
                signal,
                security,
            });
        }
    }
    networks.sort_by(|a, b| b.signal.cmp(&a.signal));
    (networks, active_ssid)
}

pub fn parse_devices(text: &str) -> DeviceInfo {
    let mut info = DeviceInfo {
        has_wifi: false,
        wifi_device: None,
        connected_device: None,
        connected_ssid_profile: None,
        connected_wired: None,
        connected_wired_device: None,
    };
    for line in text.lines() {
        let f = split_terse(line);
        let device = f.first().map(String::as_str).unwrap_or("");
        let kind = f.get(1).map(String::as_str).unwrap_or("");
        let state = f.get(2).map(String::as_str).unwrap_or("");
        let connection = f.get(3).map(String::as_str).unwrap_or("");
        if kind == "wifi" {
            info.has_wifi = true;
            if info.wifi_device.is_none() {
                info.wifi_device = Some(device.to_string());
            }
        }
        if state == "connected" && !connection.is_empty() && connection != "--" {
            if kind == "wifi" {
                info.connected_device = Some(device.to_string());
                info.connected_ssid_profile = Some(connection.to_string());
            } else if kind == "ethernet" {
                info.connected_wired = Some(connection.to_string());
                info.connected_wired_device = Some(device.to_string());
            }
        }
    }
    info
}

pub fn parse_saved_profiles(text: &str) -> Vec<String> {
    let mut profiles = Vec::new();
    for line in text.lines() {
        let f = split_terse(line);
        let name = f.first().cloned().unwrap_or_default();
        let typ = f.get(1).cloned().unwrap_or_default();
        if typ == "802-11-wireless" && !name.is_empty() && name != "--" {
            profiles.push(name);
        }
    }
    profiles
}

fn delete_wifi_profiles(ssid: &str) -> usize {
    let output = Command::new("timeout")
        .args(["10", "nmcli", "-t", "-f", "NAME,TYPE", "connection", "show"])
        .env("LC_ALL", "C")
        .output();
    if let Ok(out) = output {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let profiles = parse_saved_profiles(&text);
            let mut count = 0;
            for profile in profiles {
                if profile == ssid {
                    let del = Command::new("timeout")
                        .args(["10", "nmcli", "connection", "delete", "id", &profile])
                        .env("LC_ALL", "C")
                        .output();
                    if del.map_or(false, |d| d.status.success()) {
                        count += 1;
                    }
                }
            }
            return count;
        }
    }
    0
}

fn redact_password(text: &str, password: &str) -> String {
    if password.is_empty() {
        return text.to_string();
    }
    text.replace(password, "[REDACTED]")
}

pub fn validate_password(security: &str, password: &str) -> Result<(), String> {
    if security == "--" || security.is_empty() {
        return Ok(());
    }
    if security.contains("802.1X") {
        if password.is_empty() {
            return Err("Enterprise network requires an identity and password".to_string());
        }
        return Ok(());
    }
    if security.contains("WEP") && !security.contains("WPA") {
        let len = password.len();
        let is_hex = password.chars().all(|c| c.is_ascii_hexdigit());
        if len == 5 || len == 13 {
            return Ok(());
        }
        if (len == 10 || len == 26) && is_hex {
            return Ok(());
        }
        return Err("WEP password must be 5 or 13 ASCII characters, or 10 or 26 hex digits".to_string());
    }
    if password.len() < 8 {
        return Err("Password must be at least 8 characters".to_string());
    }
    if password.len() > 63 {
        let is_hex = password.len() == 64 && password.chars().all(|c| c.is_ascii_hexdigit());
        if !is_hex {
            return Err("Password must be at most 63 characters (or 64 hex digits for WPA-PSK)".to_string());
        }
    }
    Ok(())
}

/// Read the active connections, wired state, Wi-Fi radio and nearby networks.
pub fn scan() -> NetworkSnapshot {
    scan_with(false)
}

/// Scan with an explicit NetworkManager rescan first. Use this for the Refresh
/// button, not for the periodic poll.
pub fn scan_fresh() -> NetworkSnapshot {
    scan_with(true)
}

fn scan_with(force_rescan: bool) -> NetworkSnapshot {
    let mut snapshot = NetworkSnapshot {
        wifi_enabled: true,
        ..Default::default()
    };

    let devices_text = match run_nmcli(&[
        "-t",
        "-f",
        "DEVICE,TYPE,STATE,CONNECTION",
        "device",
        "status",
    ]) {
        Ok(text) => text,
        Err(err) => {
            snapshot.error = Some(err);
            return snapshot;
        }
    };
    snapshot.available = true;

    let device_info = parse_devices(&devices_text);
    snapshot.has_wifi = device_info.has_wifi;
    snapshot.wifi_device = device_info.wifi_device;
    snapshot.connected_device = device_info.connected_device;
    snapshot.connected_ssid = device_info.connected_ssid_profile;
    snapshot.connected_wired = device_info.connected_wired;
    snapshot.connected_wired_device = device_info.connected_wired_device;

    if let Ok(radio) = run_nmcli(&["radio", "wifi"]) {
        snapshot.wifi_enabled = radio.trim() != "disabled";
    }

    if !snapshot.has_wifi && snapshot.connected_device.is_none() {
        snapshot.has_wifi = run_nmcli(&["-t", "-f", "DEVICE,TYPE", "device", "status"])
            .map(|t| {
                t.lines()
                    .any(|l| split_terse(l).get(1).map(|s| s == "wifi").unwrap_or(false))
            })
            .unwrap_or(false);
    }

    if snapshot.wifi_enabled && snapshot.has_wifi {
        let mut args = vec![
            "-t",
            "-f",
            "ACTIVE,SSID,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
        ];
        if force_rescan {
            args.extend(["--rescan", "yes"]);
        } else {
            args.extend(["--rescan", "no"]);
        }
        let timeout = if force_rescan { 25 } else { 10 };
        let list = run_nmcli_timeout(timeout, &args).or_else(|_| {
            run_nmcli(&[
                "-t",
                "-f",
                "ACTIVE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
            ])
        });
        if let Ok(text) = list {
            let (networks, active_ssid) = parse_wifi_list(&text);
            snapshot.networks = networks;
            if active_ssid.is_some() {
                snapshot.connected_ssid = active_ssid;
            }
        }
    }

    let saved_profiles = run_nmcli(&[
        "-t",
        "-f",
        "NAME,TYPE",
        "connection",
        "show",
    ]).ok();
    if let Some(text) = saved_profiles {
        snapshot.saved_ssids = parse_saved_profiles(&text);
    }

    snapshot
}

pub fn spawn_scan(force_rescan: bool) -> Receiver<NetworkSnapshot> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let snapshot = if force_rescan {
            scan_fresh()
        } else {
            scan()
        };
        let _ = tx.send(snapshot);
    });
    rx
}

pub fn set_wifi_enabled(on: bool) -> Result<String, String> {
    if on {
        enable_wifi()
    } else {
        let res = Command::new("timeout")
            .args(["15", "nmcli", "radio", "wifi", "off"])
            .env("LC_ALL", "C")
            .output();
        match res {
            Ok(out) if out.status.success() => Ok("Wi-Fi disabled".to_string()),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                Err(if err.is_empty() { "Could not disable Wi-Fi".to_string() } else { err })
            }
            Err(e) => Err(format!("cannot run nmcli: {e}")),
        }
    }
}

pub fn enable_wifi() -> Result<String, String> {
    let _ = Command::new("timeout")
        .args(["5", "rfkill", "unblock", "wifi"])
        .output();
    let _ = Command::new("timeout")
        .args(["5", "nmcli", "radio", "wifi", "on"])
        .env("LC_ALL", "C")
        .output();
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let rescan = Command::new("timeout")
        .args(["20", "nmcli", "device", "wifi", "rescan"])
        .env("LC_ALL", "C")
        .output();
    let radio_on = run_nmcli(&["radio", "wifi"])
        .map(|s| s.trim() == "enabled")
        .unwrap_or(false);
    match rescan {
        Ok(out) if out.status.success() => Ok("Wi-Fi enabled".to_string()),
        Ok(_out) if radio_on => Ok("Wi-Fi enabled (scan still running)".to_string()),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "Could not enable Wi-Fi".to_string()
            } else {
                err
            })
        }
        Err(e) => {
            if radio_on {
                Ok("Wi-Fi enabled".to_string())
            } else {
                Err(format!("cannot run nmcli: {e}"))
            }
        }
    }
}

fn connect_once(ssid: &str, password: Option<&str>) -> Result<String, String> {
    let mut cmd = Command::new("timeout");
    cmd.arg("60").arg("nmcli");
    if password.is_some() {
        cmd.arg("--ask");
    }
    cmd.args(["device", "wifi", "connect", ssid]);
    cmd.env("LC_ALL", "C");
    let output = match password {
        Some(pw) => {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("cannot run nmcli: {err}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = writeln!(stdin, "{pw}");
            }
            child
                .wait_with_output()
                .map_err(|err| format!("cannot run nmcli: {err}"))?
        }
        None => cmd
            .output()
            .map_err(|err| format!("cannot run nmcli: {err}"))?,
    };
    if output.status.success() {
        Ok(format!("Connected to {ssid}"))
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !err.is_empty() {
            err
        } else if !out.is_empty() {
            out
        } else {
            "Connection failed".to_string()
        };
        let redacted = if let Some(pw) = password {
            redact_password(&msg, pw)
        } else {
            msg
        };
        let clean = redacted.replace("Error: ", "");
        if clean.contains("Secrets were required") || clean.contains("secrets") {
            Err("Password required or incorrect. Check if the network is Enterprise (802.1X).".to_string())
        } else if clean.contains("802.1X") {
            Err("Enterprise authentication failed. Check identity and password.".to_string())
        } else if output.status.code() == Some(124) {
            Err("Connection timed out. Try again or check signal strength.".to_string())
        } else {
            Err(clean)
        }
    }
}

pub fn connect(ssid: &str, password: Option<&str>) -> Result<String, String> {
    let password = password.filter(|pw| !pw.is_empty());

    // Best-effort radio unblock; NetworkManager (root) is authoritative, so
    // a /dev/rfkill permission error here must not block connecting.
    let _ = Command::new("timeout")
        .args(["5", "rfkill", "unblock", "wifi"])
        .output();
    let _ = Command::new("timeout")
        .args(["5", "nmcli", "radio", "wifi", "on"])
        .output();

    if password.is_some() {
        // Drop any stale profile first so the entered password is what
        // NetworkManager actually tries.
        let _ = delete_wifi_profiles(ssid);
        match connect_once(ssid, password) {
            Ok(msg) => Ok(msg),
            Err(_) => {
                // One retry: a stale profile or a scan race is the common
                // cause of a first-attempt failure on real hardware.
                let _ = delete_wifi_profiles(ssid);
                std::thread::sleep(std::time::Duration::from_millis(1500));
                let _ = Command::new("timeout")
                    .args(["15", "nmcli", "device", "wifi", "rescan"])
                    .output();
                let res = connect_once(ssid, password);
                if res.is_err() {
                    let _ = delete_wifi_profiles(ssid);
                }
                res
            }
        }
    } else {
        match connect_once(ssid, None) {
            Ok(msg) => Ok(msg),
            Err(err) => {
                // Only delete saved profile on auth/secrets failure.
                // Transient DHCP/signal failures should not destroy the saved password.
                let is_auth_failure = err.contains("Secrets were required")
                    || err.contains("secrets")
                    || err.contains("Password required or incorrect")
                    || err.contains("802.1X");
                if is_auth_failure && delete_wifi_profiles(ssid) > 0 {
                    Err(format!("{err} (Saved profile removed; please enter password)"))
                } else {
                    Err(err)
                }
            }
        }
    }
}

pub fn connect_enterprise(ssid: &str, identity: &str, password: &str) -> Result<String, String> {
    if identity.is_empty() {
        return Err("Enterprise network requires a non-empty identity".to_string());
    }
    let _ = delete_wifi_profiles(ssid);
    let profile_name = ssid.to_string();
    let add_cmd = Command::new("timeout")
        .args([
            "15", "nmcli", "connection", "add", "type", "wifi",
            "con-name", &profile_name,
            "ssid", ssid,
            "wifi-sec.key-mgmt", "wpa-eap",
            "802-1x.eap", "peap",
            "802-1x.phase2-auth", "mschapv2",
            "802-1x.identity", identity,
        ])
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("Failed to create profile: {e}"))?;
    if !add_cmd.status.success() {
        let err = String::from_utf8_lossy(&add_cmd.stderr).trim().to_string();
        return Err(redact_password(&err, password));
    }
    let temp_dir = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let suffix = format!("{}_{}", std::process::id(), nanos);
    let filename = format!("nmcli_passwd_{}", suffix);
    let path = temp_dir.join(filename);
    let passwd_content = format!("802-1x.password:{}\n", password);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("Failed to create password file: {e}"))?;
    if let Err(e) = file.write_all(passwd_content.as_bytes()) {
        let _ = std::fs::remove_file(&path);
        return Err(format!("Failed to write password file: {e}"));
    }
    drop(file);
    let up_cmd = Command::new("timeout")
        .args(["60", "nmcli", "connection", "up", "id", &profile_name, "passwd-file"])
        .arg(&path)
        .env("LC_ALL", "C")
        .output();
    let _ = std::fs::remove_file(&path);
    let up_cmd = match up_cmd {
        Ok(cmd) => cmd,
        Err(e) => {
            let _ = delete_wifi_profiles(ssid);
            return Err(format!("Failed to run nmcli: {e}"));
        }
    };
    if up_cmd.status.success() {
        Ok(format!("Connected to {ssid} (Enterprise)"))
    } else {
        let _ = delete_wifi_profiles(ssid);
        let err = String::from_utf8_lossy(&up_cmd.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&up_cmd.stdout).trim().to_string();
        let msg = if !err.is_empty() { err } else { out };
        let redacted = redact_password(&msg, password);
        let clean = redacted.replace("Error: ", "");
        if clean.contains("Secrets were required") || clean.contains("secrets") {
            Err("Enterprise authentication failed. Check identity and password.".to_string())
        } else if up_cmd.status.code() == Some(124) {
            Err("Connection timed out. Try again or check signal strength.".to_string())
        } else {
            Err(clean)
        }
    }
}

pub fn forget(ssid: &str) -> Result<String, String> {
    let count = delete_wifi_profiles(ssid);
    if count > 0 {
        Ok(format!("Forgot {ssid}"))
    } else {
        Err(format!("No saved profile for {ssid}"))
    }
}

pub fn disconnect(device: &str) -> Result<(), String> {
    let output = Command::new("timeout")
        .arg("20")
        .arg("nmcli")
        .args(["device", "disconnect", device])
        .env("LC_ALL", "C")
        .output()
        .map_err(|err| format!("cannot run nmcli: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_terse() {
        assert_eq!(split_terse("a:b:c"), vec!["a", "b", "c"]);
        assert_eq!(split_terse("a\\:b:c"), vec!["a:b", "c"]);
        assert_eq!(split_terse("a\\\\:b"), vec!["a\\", "b"]);
        assert_eq!(split_terse("a\\:b\\:c"), vec!["a:b:c"]);
        assert_eq!(split_terse(""), vec![""]);
        assert_eq!(split_terse("single"), vec!["single"]);
    }

    #[test]
    fn test_parse_wifi_list() {
        let text = "yes:MySSID:75:WPA2\nno:MySSID:50:WPA2\nno:Other:80:--\nno::0:\nno:--:0:";
        let (networks, active) = parse_wifi_list(text);
        assert_eq!(networks.len(), 2);
        assert_eq!(networks[0].ssid, "Other");
        assert_eq!(networks[0].signal, 80);
        assert_eq!(networks[0].security, "--");
        assert_eq!(networks[1].ssid, "MySSID");
        assert_eq!(networks[1].signal, 75);
        assert_eq!(networks[1].security, "WPA2");
        assert_eq!(active, Some("MySSID".to_string()));
    }

    #[test]
    fn test_parse_devices() {
        let text = "wlan0:wifi:connected:MyWiFi\neth0:ethernet:connected:Wired\nlo:loopback:unmanaged:--";
        let info = parse_devices(text);
        assert!(info.has_wifi);
        assert_eq!(info.wifi_device, Some("wlan0".to_string()));
        assert_eq!(info.connected_device, Some("wlan0".to_string()));
        assert_eq!(info.connected_ssid_profile, Some("MyWiFi".to_string()));
        assert_eq!(info.connected_wired, Some("Wired".to_string()));
        assert_eq!(info.connected_wired_device, Some("eth0".to_string()));
    }

    #[test]
    fn test_parse_saved_profiles() {
        let text = "MyWiFi:802-11-wireless\nWired:ethernet\nOther:802-11-wireless";
        let profiles = parse_saved_profiles(text);
        assert_eq!(profiles, vec!["MyWiFi", "Other"]);
    }

    #[test]
    fn test_validate_password() {
        assert!(validate_password("--", "").is_ok());
        assert!(validate_password("", "").is_ok());
        assert!(validate_password("WPA2", "short").is_err());
        assert!(validate_password("WPA2", "long enough password").is_ok());
        assert!(validate_password("WPA2", &"a".repeat(64)).is_ok());
        assert!(validate_password("WPA2", &"a".repeat(65)).is_err());
        assert!(validate_password("WEP", "12345").is_ok());
        assert!(validate_password("WEP", "12345678901").is_err());
        assert!(validate_password("WEP", &"a".repeat(10)).is_ok());
        assert!(validate_password("WEP", &"a".repeat(26)).is_ok());
        assert!(validate_password("WEP", &"g".repeat(10)).is_err());
        assert!(validate_password("WPA2 802.1X", "").is_err());
        assert!(validate_password("WPA2 802.1X", "user").is_ok());
    }

    #[test]
    fn test_security_label() {
        let net = WifiNetwork { ssid: "".to_string(), signal: 0, security: "--".to_string() };
        assert_eq!(net.security_label(), "Open");
        let net = WifiNetwork { ssid: "".to_string(), signal: 0, security: "WEP".to_string() };
        assert_eq!(net.security_label(), "WEP");
        let net = WifiNetwork { ssid: "".to_string(), signal: 0, security: "WPA2".to_string() };
        assert_eq!(net.security_label(), "WPA/WPA2");
        let net = WifiNetwork { ssid: "".to_string(), signal: 0, security: "WPA3".to_string() };
        assert_eq!(net.security_label(), "WPA3");
        let net = WifiNetwork { ssid: "".to_string(), signal: 0, security: "WPA2 WPA3".to_string() };
        assert_eq!(net.security_label(), "WPA2/WPA3");
        let net = WifiNetwork { ssid: "".to_string(), signal: 0, security: "WPA2 802.1X".to_string() };
        assert_eq!(net.security_label(), "Enterprise (802.1X)");
    }

    #[test]
    fn test_redact_password() {
        assert_eq!(redact_password("hello secret123 world", "secret123"), "hello [REDACTED] world");
        assert_eq!(redact_password("no password here", "missing"), "no password here");
        assert_eq!(redact_password("secret", "secret"), "[REDACTED]");
        assert_eq!(redact_password("hello", ""), "hello");
    }
}
