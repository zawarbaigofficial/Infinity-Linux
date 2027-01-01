use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipKind {
    Text,
    Image,
    Files,
}

impl ClipKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ClipKind::Text => "text",
            ClipKind::Image => "image",
            ClipKind::Files => "files",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "image" => ClipKind::Image,
            "files" => ClipKind::Files,
            _ => ClipKind::Text,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClipEntry {
    pub id: String,
    pub kind: ClipKind,
    pub created: u64,
    pub pinned: bool,
    pub preview: String,
    pub blob: Option<String>,
    pub files: Vec<String>,
    pub cut: bool,
    pub size: u64,
}

pub fn store_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".local").join("share")
        });
    base.join("infinity-clipboard")
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".cache")
        });
    base.join("infinity-clipboard")
}

fn set_permissions(path: &Path, mode: u32) {
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

fn ensure_dirs() -> io::Result<(PathBuf, PathBuf)> {
    let s_dir = store_dir();
    let b_dir = s_dir.join("blobs");
    fs::create_dir_all(&b_dir)?;
    set_permissions(&s_dir, 0o700);
    set_permissions(&b_dir, 0o700);

    let c_dir = cache_dir();
    fs::create_dir_all(&c_dir)?;
    set_permissions(&c_dir, 0o700);

    Ok((s_dir, b_dir))
}

pub fn fnv1a(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in data {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

pub fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn load() -> Vec<ClipEntry> {
    let (s_dir, _) = match ensure_dirs() {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let index_path = s_dir.join("index.tsv");
    let file = match File::open(index_path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    let reader = BufReader::new(file);
    let mut entries = Vec::new();

    for line in reader.lines() {
        if let Ok(l) = line {
            let parts: Vec<&str> = l.split('\t').collect();
            if parts.len() < 8 {
                continue;
            }
            let id = unescape_field(parts[0]);
            let kind = ClipKind::from_str(&unescape_field(parts[1]));
            let created = parts[2].parse().unwrap_or(0);
            let pinned = parts[3] == "1";
            let preview = unescape_field(parts[4]);
            let blob_raw = unescape_field(parts[5]);
            let blob = if blob_raw.is_empty() { None } else { Some(blob_raw) };
            let cut = parts[6] == "1";
            let size = parts[7].parse().unwrap_or(0);

            let mut files = Vec::new();
            for f in &parts[8..] {
                if !f.is_empty() {
                    files.push(unescape_field(f));
                }
            }

            entries.push(ClipEntry {
                id,
                kind,
                created,
                pinned,
                preview,
                blob,
                files,
                cut,
                size,
            });
        }
    }
    entries
}

pub fn save(entries: &[ClipEntry]) -> io::Result<()> {
    let (s_dir, _) = ensure_dirs()?;
    let index_path = s_dir.join("index.tsv");
    let tmp_path = s_dir.join("index.tsv.tmp");

    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        set_permissions(&tmp_path, 0o600);

        for e in entries {
            let blob_str = e.blob.as_deref().unwrap_or("");
            let mut line = format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                escape_field(&e.id),
                escape_field(e.kind.as_str()),
                e.created,
                if e.pinned { 1 } else { 0 },
                escape_field(&e.preview),
                escape_field(blob_str),
                if e.cut { 1 } else { 0 },
                e.size
            );
            for f in &e.files {
                line.push('\t');
                line.push_str(&escape_field(f));
            }
            line.push('\n');
            file.write_all(line.as_bytes())?;
        }
        file.flush()?;
    }

    fs::rename(tmp_path, index_path)?;
    Ok(())
}

pub fn blob_path(entry: &ClipEntry) -> Option<PathBuf> {
    let blob_name = entry.blob.as_ref()?;
    let (_, b_dir) = ensure_dirs().ok()?;
    Some(b_dir.join(blob_name))
}

pub fn read_blob(entry: &ClipEntry) -> io::Result<Vec<u8>> {
    let path = blob_path(entry).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No blob"))?;
    fs::read(path)
}

pub fn write_blob(id: &str, data: &[u8]) -> io::Result<String> {
    let (_, b_dir) = ensure_dirs()?;
    let hash = fnv1a(data);
    let filename = format!("{:016x}-{}", hash, id);
    let path = b_dir.join(&filename);
    fs::write(&path, data)?;
    set_permissions(&path, 0o600);
    Ok(filename)
}

pub fn current_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn add(mut entry: ClipEntry) -> io::Result<()> {
    let mut entries = load();

    let hash_prefix: String = if let Some(b) = &entry.blob {
        b.split('-').next().unwrap_or(&entry.id).to_string()
    } else if entry.kind == ClipKind::Files {
        let mut data = Vec::new();
        data.extend_from_slice(if entry.cut { b"cut" } else { b"copy" });
        for f in &entry.files {
            data.extend_from_slice(f.as_bytes());
        }
        let h = fnv1a(&data);
        let s = format!("{:016x}", h);
        entry.id = format!("{}-{}", s, entry.created);
        s
    } else {
        let h = fnv1a(entry.preview.as_bytes());
        let s = format!("{:016x}", h);
        entry.id = format!("{}-{}", s, entry.created);
        s
    };

    let mut existing_idx = None;
    for (i, existing) in entries.iter().enumerate() {
        let existing_prefix = if let Some(b) = &existing.blob {
            b.split('-').next().unwrap_or(&existing.id)
        } else {
            existing.id.split('-').next().unwrap_or(&existing.id)
        };
        if existing_prefix == hash_prefix.as_str() {
            existing_idx = Some(i);
            break;
        }
    }

    if let Some(idx) = existing_idx {
        let mut existing = entries.remove(idx);
        existing.created = current_timestamp();
        existing.pinned = existing.pinned || entry.pinned;
        if entry.blob.is_some() {
            existing.blob = entry.blob;
        }
        if !entry.files.is_empty() {
            existing.files = entry.files;
            existing.cut = entry.cut;
        }
        existing.preview = entry.preview;
        existing.size = entry.size;
        entries.insert(0, existing);
    } else {
        entries.insert(0, entry);
    }

    // Prune unpinned beyond 200 total
    let mut unpinned_count = 0;
    let mut new_entries = Vec::new();
    for e in entries {
        if e.pinned {
            new_entries.push(e);
        } else {
            unpinned_count += 1;
            if unpinned_count <= 200 {
                new_entries.push(e);
            } else if let Some(p) = blob_path(&e) {
                let _ = fs::remove_file(p);
            }
        }
    }

    save(&new_entries)
}

pub fn toggle_pin(id: &str) -> io::Result<bool> {
    let mut entries = load();
    let mut new_state = false;
    for e in &mut entries {
        if e.id == id {
            e.pinned = !e.pinned;
            new_state = e.pinned;
            break;
        }
    }
    save(&entries)?;
    Ok(new_state)
}

pub fn remove(id: &str) -> io::Result<()> {
    let mut entries = load();
    let mut removed = None;
    entries.retain(|e| {
        if e.id == id {
            removed = Some(e.clone());
            false
        } else {
            true
        }
    });
    if let Some(e) = removed {
        if let Some(p) = blob_path(&e) {
            let _ = fs::remove_file(p);
        }
    }
    save(&entries)
}

pub fn clear_unpinned() -> io::Result<()> {
    let mut entries = load();
    let mut kept = Vec::new();
    for e in entries {
        if e.pinned {
            kept.push(e);
        } else if let Some(p) = blob_path(&e) {
            let _ = fs::remove_file(p);
        }
    }
    save(&kept)
}

pub fn mark_skip_hash(hash: u64) {
    if let Ok((_, _)) = ensure_dirs() {
        let p = cache_dir().join("skip");
        let expiry = current_timestamp() + 120;
        let data = format!("{} {}\n", hash, expiry);
        if let Ok(mut f) = OpenOptions::new().write(true).create(true).append(true).open(&p) {
            set_permissions(&p, 0o600);
            let _ = f.write_all(data.as_bytes());
        }
    }
}

pub fn should_skip(hash: u64) -> bool {
    let p = cache_dir().join("skip");
    let file = match File::open(&p) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let reader = BufReader::new(file);
    let now = current_timestamp();
    let mut lines = Vec::new();
    let mut matched = false;

    for line in reader.lines() {
        if let Ok(l) = line {
            let parts: Vec<&str> = l.split_whitespace().collect();
            if parts.len() == 2 {
                if let (Ok(h), Ok(exp)) = (parts[0].parse::<u64>(), parts[1].parse::<u64>()) {
                    if exp > now {
                        if h == hash {
                            matched = true;
                        }
                        // Keep the matched line until expiry: consuming it
                        // let a skipped secret be recorded on the next poll.
                        lines.push((h, exp));
                    }
                }
            }
        }
    }

    if let Ok(mut f) = File::create(&p) {
        set_permissions(&p, 0o600);
        for (h, exp) in lines {
            let _ = writeln!(f, "{} {}", h, exp);
        }
    }

    matched
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut res = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(val) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                res.push(val);
                i += 3;
                continue;
            }
        }
        res.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&res).into_owned()
}

pub fn file_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for c in path.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' | '/' => uri.push(c),
            _ => {
                let mut buf = [0; 4];
                for b in c.encode_utf8(&mut buf).as_bytes() {
                    uri.push_str(&format!("%{:02X}", b));
                }
            }
        }
    }
    uri
}

fn run_wl_paste(args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("wl-paste")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if output.status.success() {
        Some(output.stdout)
    } else {
        None
    }
}

/// Last recorded content hash (polling-fallback dedup; --watch fires only
/// on change, in a fresh --capture-once process each time).
fn is_new_capture(hash: u64) -> bool {
    static LAST: Mutex<Option<u64>> = Mutex::new(None);
    let mut g = LAST.lock().unwrap();
    if *g == Some(hash) {
        false
    } else {
        *g = Some(hash);
        true
    }
}

pub fn capture_once() -> bool {
    let types_out = match run_wl_paste(&["--list-types"]) {
        Some(o) => o,
        None => return false,
    };
    let types_str = String::from_utf8_lossy(&types_out);
    let types: Vec<&str> = types_str.lines().collect();
    // Password managers mark secrets with this hint: never record them.
    if types.iter().any(|t| t.contains("passwordManagerHint") || *t == "x-kde-passwordManagerHint") {
        return true;
    }

    let created = current_timestamp();

    // 1. Files
    let mut is_files = false;
    let mut cut = false;
    if types.iter().any(|&t| t == "x-special/gnome-copied-files") {
        if let Some(bytes) = run_wl_paste(&["--type", "x-special/gnome-copied-files"]) {
            is_files = true;
            let s = String::from_utf8_lossy(&bytes);
            let mut lines = s.lines();
            if let Some(first) = lines.next() {
                if first.to_lowercase().contains("cut") {
                    cut = true;
                }
            }
        }
    } else if types.iter().any(|&t| t == "text/uri-list") {
        is_files = true;
    }

    if is_files {
        if let Some(bytes) = run_wl_paste(&["--type", "text/uri-list"]) {
            let s = String::from_utf8_lossy(&bytes);
            let mut files = Vec::new();
            for line in s.lines() {
                let line = line.trim();
                if line.starts_with('#') || line.is_empty() {
                    continue;
                }
                let path_str = if line.starts_with("file://") {
                    percent_decode(&line[7..])
                } else {
                    percent_decode(line)
                };
                if !path_str.is_empty() {
                    files.push(path_str);
                }
            }
            if !files.is_empty() {
                let mut hash_data = Vec::new();
                hash_data.extend_from_slice(if cut { b"cut" } else { b"copy" });
                for f in &files {
                    hash_data.extend_from_slice(f.as_bytes());
                }
                let hash = fnv1a(&hash_data);
                if should_skip(hash) || !is_new_capture(hash) {
                    return true;
                }

                let preview = if files.len() == 1 {
                    Path::new(&files[0])
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| files[0].clone())
                } else {
                    format!("{} files", files.len())
                };

                let entry = ClipEntry {
                    id: String::new(),
                    kind: ClipKind::Files,
                    created,
                    pinned: false,
                    preview,
                    blob: None,
                    files,
                    cut,
                    size: 0,
                };
                let _ = add(entry);
                return true;
            }
        }
    }

    // 2. Image
    if types.iter().any(|&t| t == "image/png") {
        if let Some(bytes) = run_wl_paste(&["--type", "image/png"]) {
            if bytes.len() <= 10 * 1024 * 1024 && !bytes.is_empty() {
                let hash = fnv1a(&bytes);
                if should_skip(hash) || !is_new_capture(hash) {
                    return true;
                }

                let id_temp = format!("{:016x}-{}", hash, created);
                let blob_name = match write_blob(&id_temp, &bytes) {
                    Ok(n) => n,
                    Err(_) => return false,
                };

                let mut preview = "Image".to_string();
                if bytes.len() > 24 && &bytes[1..4] == b"PNG" {
                    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
                    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
                    preview = format!("Image {}x{}", w, h);
                }

                let entry = ClipEntry {
                    id: id_temp,
                    kind: ClipKind::Image,
                    created,
                    pinned: false,
                    preview,
                    blob: Some(blob_name),
                    files: Vec::new(),
                    cut: false,
                    size: bytes.len() as u64,
                };
                let _ = add(entry);
                return true;
            }
        }
    }

    // 3. Text
    let text_type = if types.contains(&"text/plain;charset=utf-8") {
        "text/plain;charset=utf-8"
    } else if types.contains(&"text/plain") {
        "text/plain"
    } else if types.contains(&"UTF8_STRING") {
        "UTF8_STRING"
    } else {
        return false;
    };

    if let Some(bytes) = run_wl_paste(&["--type", text_type]) {
        if bytes.len() <= 1024 * 1024 && !bytes.is_empty() {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.trim().is_empty() {
                return false;
            }

            let hash = fnv1a(text.as_bytes());
            if should_skip(hash) || !is_new_capture(hash) {
                return true;
            }

            let single_line: String = text
                .chars()
                .map(|c| if c.is_control() && c != '\t' { ' ' } else { c })
                .collect();
            let preview: String = single_line.chars().take(120).collect();

            let id_temp = format!("{:016x}-{}", hash, created);
            let blob_name = match write_blob(&id_temp, text.as_bytes()) {
                Ok(n) => n,
                Err(_) => return false,
            };

            let entry = ClipEntry {
                id: id_temp,
                kind: ClipKind::Text,
                created,
                pinned: false,
                preview,
                blob: Some(blob_name),
                files: Vec::new(),
                cut: false,
                size: text.len() as u64,
            };
            let _ = add(entry);
            return true;
        }
    }

    false
}

pub fn daemon() {
    // Event-driven: wl-paste --watch runs the command on every selection
    // change (data-control protocol; labwc/wlroots provides it). The sh
    // wrapper drains stdin (selection bytes we re-query by type) so a
    // large selection cannot block wl-paste on a full pipe.
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "infinity-clipboard".to_string());
    loop {
        let status = Command::new("wl-paste")
            .args([
                "--watch",
                "sh",
                "-c",
                "cat >/dev/null 2>&1; exec \"$0\" --capture-once",
                &exe,
            ])
            .status();
        match status {
            Ok(s) if s.success() => thread::sleep(Duration::from_secs(1)),
            _ => {
                // No data-control / wl-paste missing: poll, deduped by hash.
                for _ in 0..30 {
                    capture_once();
                    thread::sleep(Duration::from_millis(700));
                }
            }
        }
    }
}

pub fn copy_entry_to_clipboard(entry: &ClipEntry) -> io::Result<()> {
    if let Some(blob_name) = &entry.blob {
        if let Some(path) = blob_path(entry) {
            let bytes = fs::read(&path)?;
            let hash = fnv1a(&bytes);
            mark_skip_hash(hash);

            let mut cmd = match entry.kind {
                ClipKind::Image => {
                    let mut c = Command::new("wl-copy");
                    c.arg("--type").arg("image/png");
                    c
                }
                _ => {
                    let mut c = Command::new("wl-copy");
                    c.arg("--type").arg("text/plain;charset=utf-8");
                    c
                }
            };

            let mut child = cmd.stdin(Stdio::piped()).spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(&bytes)?;
            }
            let _ = child.wait();
        }
    } else if entry.kind == ClipKind::Files && !entry.files.is_empty() {
        let mut uris = String::new();
        for f in &entry.files {
            uris.push_str(&file_uri(f));
            uris.push_str("\r\n");
        }
        let hash_data = uris.as_bytes();
        let hash = fnv1a(hash_data);
        mark_skip_hash(hash);
        // Daemon hashes files as copy|cut + paths; mark that too, else the
        // re-offer is re-recorded and bumped. NOTE: single wl-copy type, so
        // cut semantics / x-special/gnome-copied-files cannot be re-offered;
        // paste from history always copies.
        let mut daemon_hash_data = Vec::new();
        daemon_hash_data.extend_from_slice(if entry.cut { b"cut" } else { b"copy" });
        for f in &entry.files {
            daemon_hash_data.extend_from_slice(f.as_bytes());
        }
        mark_skip_hash(fnv1a(&daemon_hash_data));

        let mut child = Command::new("wl-copy")
            .arg("--type")
            .arg("text/uri-list")
            .stdin(Stdio::piped())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(hash_data)?;
        }
        let _ = child.wait();
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct CopyProgress {
    pub done: u64,
    pub total: u64,
    pub current: String,
    pub finished: bool,
    pub error: Option<String>,
    pub cancelled: bool,
}

fn get_path_size(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Symlinks not allowed"));
    }
    if meta.is_dir() {
        let mut sum = 0;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            sum += get_path_size(&entry.path())?;
        }
        Ok(sum)
    } else {
        Ok(meta.len())
    }
}

fn copy_recursive(
    src: &Path,
    dest: &Path,
    progress: &Arc<Mutex<CopyProgress>>,
    cancel: &Arc<AtomicBool>,
) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
    }

    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Symlinks not allowed"));
    }

    if meta.is_dir() {
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let file_name = entry.file_name();
            copy_recursive(&entry.path(), &dest.join(file_name), progress, cancel)?;
        }
    } else {
        {
            let mut p = progress.lock().unwrap();
            p.current = src.to_string_lossy().into_owned();
        }

        let mut reader = File::open(src)?;
        let mut writer = File::create(dest)?;
        let mut buf = vec![0u8; 1024 * 1024];

        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;

            let mut p = progress.lock().unwrap();
            p.done += n as u64;
        }
    }
    Ok(())
}

fn unique_dest_path(dest_dir: &Path, name: &str) -> PathBuf {
    let mut candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();

    let mut i = 1;
    loop {
        let new_name = format!("{} ({}){}", stem, i, ext);
        candidate = dest_dir.join(new_name);
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}

pub fn copy_files_async(
    files: Vec<String>,
    dest_dir: PathBuf,
    move_files: bool,
    progress: Arc<Mutex<CopyProgress>>,
    cancel: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let mut total = 0;
        for f in &files {
            match get_path_size(Path::new(f)) {
                Ok(sz) => total += sz,
                Err(e) => {
                    let mut p = progress.lock().unwrap();
                    p.error = Some(e.to_string());
                    p.finished = true;
                    return;
                }
            }
        }

        {
            let mut p = progress.lock().unwrap();
            p.total = total;
        }

        let mut copied_sources = Vec::new();

        for f in &files {
            let src_path = Path::new(f);
            let file_name = match src_path.file_name() {
                Some(n) => n.to_string_lossy(),
                None => continue,
            };
            let dest_path = unique_dest_path(&dest_dir, &file_name);

            if let Err(e) = copy_recursive(src_path, &dest_path, &progress, &cancel) {
                let cancelled = cancel.load(Ordering::Relaxed) || e.kind() == io::ErrorKind::Interrupted;
                let mut p = progress.lock().unwrap();
                p.cancelled = cancelled;
                p.error = Some(e.to_string());
                p.finished = true;
                let _ = fs::remove_dir_all(&dest_path);
                let _ = fs::remove_file(&dest_path);
                return;
            }
            copied_sources.push(src_path.to_path_buf());
        }

        if move_files {
            for src in copied_sources {
                if src.is_dir() {
                    let _ = fs::remove_dir_all(&src);
                } else {
                    let _ = fs::remove_file(&src);
                }
            }
        }

        let mut p = progress.lock().unwrap();
        p.finished = true;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape_roundtrip() {
        let orig = "hello\tworld\nline2\\backslash\rtest";
        let escaped = escape_field(orig);
        let unescaped = unescape_field(&escaped);
        assert_eq!(orig, unescaped);
    }

    #[test]
    fn test_fnv1a() {
        let h1 = fnv1a(b"test");
        let h2 = fnv1a(b"test");
        let h3 = fnv1a(b"other");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn test_uri_encode_decode() {
        let path = "/home/user/My Document.txt";
        let uri = file_uri(path);
        assert!(uri.starts_with("file://"));
        let decoded = percent_decode(&uri[7..]);
        assert_eq!(path, decoded);
    }
}
