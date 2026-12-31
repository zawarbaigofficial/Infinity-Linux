use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand::Rng;
use rand::seq::SliceRandom;
use rand::RngCore;
use sha1::Digest;

const MAGIC: &[u8; 9] = b"INFVAULT1";
const DATA_MAGIC: &str = "INFVAULT-DATA1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: String,
    pub notes: String,
    pub tags: String,
    pub totp_secret: String,
    pub created: u64,
    pub modified: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vault {
    pub entries: Vec<Entry>,
}

#[derive(Debug)]
pub enum VaultError {
    Io(io::Error),
    WrongPassword,
    Corrupt(String),
    WeakPassword,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Io(e) => write!(f, "I/O error: {}", e),
            VaultError::WrongPassword => write!(f, "Wrong password or corrupted authentication tag"),
            VaultError::Corrupt(msg) => write!(f, "Corrupt vault: {}", msg),
            VaultError::WeakPassword => write!(f, "Password is too weak (minimum 8 characters)"),
        }
    }
}

impl std::error::Error for VaultError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            VaultError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for VaultError {
    fn from(e: io::Error) -> Self {
        VaultError::Io(e)
    }
}

pub fn vault_path() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_DATA_HOME") {
        PathBuf::from(dir).join("infinity-passwords").join("vault.enc")
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("infinity-passwords")
            .join("vault.enc")
    } else {
        PathBuf::from(".infinity-passwords/vault.enc")
    }
}

pub fn vault_exists() -> bool {
    vault_path().exists()
}

fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; 32], VaultError> {
    let params = Params::new(65536, 3, 1, Some(32)).map_err(|e| VaultError::Corrupt(e.to_string()))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon2
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| VaultError::Corrupt(e.to_string()))?;
    Ok(key)
}

fn current_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn generate_id() -> String {
    let mut bytes = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn escape_field(s: &str) -> String {
    let mut res = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => res.push_str("\\\\"),
            '\t' => res.push_str("\\t"),
            '\n' => res.push_str("\\n"),
            '\r' => res.push_str("\\r"),
            _ => res.push(c),
        }
    }
    res
}

fn unescape_field(s: &str) -> Result<String, VaultError> {
    let mut res = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => res.push('\\'),
                Some('t') => res.push('\t'),
                Some('n') => res.push('\n'),
                Some('r') => res.push('\r'),
                Some(other) => {
                    res.push('\\');
                    res.push(other);
                }
                None => return Err(VaultError::Corrupt("Trailing escape in TSV".into())),
            }
        } else {
            res.push(c);
        }
    }
    Ok(res)
}

impl Vault {
    fn serialize_plaintext(&self) -> String {
        let mut out = String::new();
        out.push_str(DATA_MAGIC);
        out.push('\n');
        for entry in &self.entries {
            let line = format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape_field(&entry.id),
                escape_field(&entry.title),
                escape_field(&entry.username),
                escape_field(&entry.password),
                escape_field(&entry.url),
                escape_field(&entry.notes),
                escape_field(&entry.tags),
                escape_field(&entry.totp_secret),
                entry.created,
                entry.modified
            );
            out.push_str(&line);
        }
        out
    }

    fn deserialize_plaintext(text: &str) -> Result<Self, VaultError> {
        let mut lines = text.lines();
        let first = lines
            .next()
            .ok_or_else(|| VaultError::Corrupt("Empty plaintext data".into()))?;
        if first != DATA_MAGIC {
            return Err(VaultError::Corrupt("Invalid data magic".into()));
        }

        let mut entries = Vec::new();
        for (idx, line) in lines.enumerate() {
            let parts: Vec<&str> = line.split('\n').collect(); // Split handled below via tab
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() != 10 {
                return Err(VaultError::Corrupt(format!(
                    "Invalid entry format at line {}",
                    idx + 2
                )));
            }

            let created = parts[8]
                .parse::<u64>()
                .map_err(|_| VaultError::Corrupt("Invalid created timestamp".into()))?;
            let modified = parts[9]
                .parse::<u64>()
                .map_err(|_| VaultError::Corrupt("Invalid modified timestamp".into()))?;

            entries.push(Entry {
                id: unescape_field(parts[0])?,
                title: unescape_field(parts[1])?,
                username: unescape_field(parts[2])?,
                password: unescape_field(parts[3])?,
                url: unescape_field(parts[4])?,
                notes: unescape_field(parts[5])?,
                tags: unescape_field(parts[6])?,
                totp_secret: unescape_field(parts[7])?,
                created,
                modified,
            });
        }

        Ok(Vault { entries })
    }

    pub fn save_to(&self, path: &Path, password: &str) -> Result<(), VaultError> {
        if password.len() < 8 {
            return Err(VaultError::WeakPassword);
        }

        let mut salt = [0u8; SALT_LEN];
        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::rngs::OsRng.fill_bytes(&mut salt);
        rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);

        let key_bytes = derive_key(password, &salt)?;
        let key = Key::from_slice(&key_bytes);
        let cipher = ChaCha20Poly1305::new(key);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let plaintext = self.serialize_plaintext();
        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|_| VaultError::Corrupt("Encryption failed".into()))?;

        let mut file_data = Vec::with_capacity(9 + SALT_LEN + NONCE_LEN + ciphertext.len());
        file_data.extend_from_slice(MAGIC);
        file_data.extend_from_slice(&salt);
        file_data.extend_from_slice(&nonce_bytes);
        file_data.extend_from_slice(&ciphertext);

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }

        let tmp_path = path.with_extension("tmp");
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp_path)?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
            }

            file.write_all(&file_data)?;
            file.sync_all()?;
        }

        fs::rename(tmp_path, path)?;
        Ok(())
    }

    pub fn save(&self, password: &str) -> Result<(), VaultError> {
        self.save_to(&vault_path(), password)
    }
}

pub fn create(password: &str) -> Result<Vault, VaultError> {
    if password.len() < 8 {
        return Err(VaultError::WeakPassword);
    }
    let path = vault_path();
    if path.exists() {
        return Err(VaultError::Corrupt("Vault already exists".into()));
    }
    let vault = Vault::default();
    vault.save_to(&path, password)?;
    Ok(vault)
}

pub fn unlock_from(path: &Path, password: &str) -> Result<Vault, VaultError> {
    if password.len() < 8 {
        return Err(VaultError::WeakPassword);
    }
    if !path.exists() {
        return Err(VaultError::Corrupt("Vault file does not exist".into()));
    }

    let file_data = fs::read(path)?;
    if file_data.len() < 9 + SALT_LEN + NONCE_LEN {
        return Err(VaultError::Corrupt("Vault file too short".into()));
    }

    if &file_data[0..9] != MAGIC {
        return Err(VaultError::Corrupt("Invalid magic header".into()));
    }

    let salt = &file_data[9..9 + SALT_LEN];
    let nonce_bytes = &file_data[9 + SALT_LEN..9 + SALT_LEN + NONCE_LEN];
    let ciphertext = &file_data[9 + SALT_LEN + NONCE_LEN..];

    let key_bytes = derive_key(password, salt)?;
    let key = Key::from_slice(&key_bytes);
    let cipher = ChaCha20Poly1305::new(key);
    let nonce = Nonce::from_slice(nonce_bytes);

    let plaintext_bytes = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| VaultError::WrongPassword)?;

    let plaintext = String::from_utf8(plaintext_bytes)
        .map_err(|_| VaultError::Corrupt("Invalid UTF-8 in decrypted data".into()))?;

    Vault::deserialize_plaintext(&plaintext)
}

pub fn unlock(password: &str) -> Result<Vault, VaultError> {
    unlock_from(&vault_path(), password)
}

pub fn generate_password(
    len: usize,
    lower: bool,
    upper: bool,
    digits: bool,
    symbols: bool,
) -> String {
    let mut rng = rand::rngs::OsRng;
    let mut chars = Vec::new();
    let mut mandatory = Vec::new();

    let lowercase_chars: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
    let uppercase_chars: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let digit_chars: &[u8] = b"0123456789";
    let symbol_chars: &[u8] = b"!@#$%^&*()_+-=[]{}|;:,.<>?";

    if lower {
        chars.extend_from_slice(lowercase_chars);
        mandatory.push(lowercase_chars[rng.gen_range(0..lowercase_chars.len())]);
    }
    if upper {
        chars.extend_from_slice(uppercase_chars);
        mandatory.push(uppercase_chars[rng.gen_range(0..uppercase_chars.len())]);
    }
    if digits {
        chars.extend_from_slice(digit_chars);
        mandatory.push(digit_chars[rng.gen_range(0..digit_chars.len())]);
    }
    if symbols {
        chars.extend_from_slice(symbol_chars);
        mandatory.push(symbol_chars[rng.gen_range(0..symbol_chars.len())]);
    }

    if chars.is_empty() || len == 0 {
        return String::new();
    }

    let mut res = Vec::with_capacity(len);
    for &m in &mandatory {
        if res.len() < len {
            res.push(m);
        }
    }

    while res.len() < len {
        let idx = rng.gen_range(0..chars.len());
        res.push(chars[idx]);
    }

    res.shuffle(&mut rng);
    String::from_utf8(res).unwrap_or_default()
}

const WORDLIST: &[&str] = &[
    "apple", "banana", "cherry", "delta", "eagle", "falcon", "grape", "honey",
    "igloo", "jungle", "koala", "lemon", "mango", "nectar", "ocean", "pencil",
    "quartz", "river", "sunset", "tiger", "umbrella", "violet", "walnut", "xenon",
    "yellow", "zebra", "anchor", "bridge", "castle", "desert", "engine", "forest",
    "garden", "harbor", "island", "jacket", "kettle", "lagoon", "magnet", "nebula",
    "orbit", "planet", "quasar", "rocket", "saddle", "temple", "unicorn", "vortex",
    "wagon", "oxygen", "yacht", "zenith", "alpha", "beta", "gamma", "theta",
    "delta", "sigma", "omega", "vector", "matrix", "cluster", "fusion", "quantum",
];

pub fn generate_passphrase(words: usize) -> String {
    let mut rng = rand::rngs::OsRng;
    let mut parts = Vec::with_capacity(words);
    for _ in 0..words {
        let idx = rng.gen_range(0..WORDLIST.len());
        parts.push(WORDLIST[idx]);
    }
    let mut phrase = parts.join("-");
    let digit = rng.gen_range(0..10);
    phrase.push('-');
    phrase.push_str(&digit.to_string());
    phrase
}

pub fn strength(password: &str) -> (u8, String) {
    let len = password.len();
    if len < 8 {
        return (0, "Very Weak".into());
    }
    let mut has_lower = false;
    let mut has_upper = false;
    let mut has_digit = false;
    let mut has_symbol = false;

    for c in password.chars() {
        if c.is_ascii_lowercase() { has_lower = true; }
        else if c.is_ascii_uppercase() { has_upper = true; }
        else if c.is_ascii_digit() { has_digit = true; }
        else { has_symbol = true; }
    }

    let variety = [has_lower, has_upper, has_digit, has_symbol]
        .iter()
        .filter(|&&x| x)
        .count();

    if len >= 12 && variety >= 3 {
        (4, "Strong".into())
    } else if len >= 10 && variety >= 2 {
        (3, "Good".into())
    } else if len >= 8 && variety >= 2 {
        (2, "Fair".into())
    } else {
        (1, "Weak".into())
    }
}

pub fn base32_decode(input: &str) -> Result<Vec<u8>, VaultError> {
    let mut cleaned = String::new();
    for c in input.chars() {
        match c {
            'A'..='Z' => cleaned.push(c),
            'a'..='z' => cleaned.push(c.to_ascii_uppercase()),
            '2'..='7' => cleaned.push(c),
            ' ' | '-' | '=' => {}
            _ => return Err(VaultError::Corrupt("Invalid base32 character".into())),
        }
    }

    let mut buffer: u64 = 0;
    let mut bits_left = 0;
    let mut output = Vec::new();

    for c in cleaned.chars() {
        let val = match c {
            'A'..='Z' => (c as u8 - b'A') as u64,
            '2'..='7' => (c as u8 - b'2' + 26) as u64,
            _ => return Err(VaultError::Corrupt("Invalid base32 character".into())),
        };
        buffer = (buffer << 5) | val;
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            output.push((buffer >> bits_left) as u8);
            buffer &= (1 << bits_left) - 1;
        }
    }
    Ok(output)
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha1::Sha1::digest(key);
        block_key[..20].copy_from_slice(&hashed);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block_key[i];
        opad[i] ^= block_key[i];
    }

    let mut inner = sha1::Sha1::new();
    inner.update(&ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = sha1::Sha1::new();
    outer.update(&opad);
    outer.update(&inner_hash);
    outer.finalize().into()
}

pub fn totp_code(secret_base32: &str, unix_time: u64) -> Option<(String, u64)> {
    let key = base32_decode(secret_base32).ok()?;
    let step = 30;
    let counter = unix_time / step;
    let remaining = step - (unix_time % step);

    let mut msg = [0u8; 8];
    for i in (0..8).rev() {
        msg[i] = ((counter >> ((7 - i) * 8)) & 0xff) as u8;
    }

    let hmac = hmac_sha1(&key, &msg);
    let offset = (hmac[19] & 0x0f) as usize;
    let binary = ((u32::from(hmac[offset]) & 0x7f) << 24)
        | ((u32::from(hmac[offset + 1]) & 0xff) << 16)
        | ((u32::from(hmac[offset + 2]) & 0xff) << 8)
        | (u32::from(hmac[offset + 3]) & 0xff);

    let otp = binary % 1_000_000;
    let code = format!("{:06}", otp);
    Some((code, remaining))
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

impl Vault {
    pub fn export_csv(&self) -> String {
        let mut out = String::new();
        out.push_str("title,username,password,url,notes,tags,totp\n");
        for entry in &self.entries {
            let line = format!(
                "{},{},{},{},{},{},{}\n",
                csv_escape(&entry.title),
                csv_escape(&entry.username),
                csv_escape(&entry.password),
                csv_escape(&entry.url),
                csv_escape(&entry.notes),
                csv_escape(&entry.tags),
                csv_escape(&entry.totp_secret),
            );
            out.push_str(&line);
        }
        out
    }

    pub fn import_csv(&mut self, text: &str) -> usize {
        // Full RFC4180 record parser: quoted fields may contain commas,
        // quotes and newlines (notes), so line-based parsing is not enough.
        let mut records: Vec<Vec<String>> = Vec::new();
        let mut field = String::new();
        let mut record: Vec<String> = Vec::new();
        let mut in_quotes = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if in_quotes {
                if c == '"' {
                    if chars.peek() == Some(&'"') {
                        field.push('"');
                        chars.next();
                    } else {
                        in_quotes = false;
                    }
                } else {
                    field.push(c);
                }
            } else if c == '"' && field.is_empty() {
                in_quotes = true;
            } else if c == ',' {
                record.push(std::mem::take(&mut field));
            } else if c == '\n' || c == '\r' {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut field));
                if record.iter().any(|f| !f.is_empty()) {
                    records.push(std::mem::take(&mut record));
                } else {
                    record.clear();
                }
            } else {
                field.push(c);
            }
        }
        if !field.is_empty() || !record.is_empty() {
            record.push(field);
            records.push(record);
        }
        let mut count = 0;
        for (i, fields) in records.into_iter().enumerate() {
            if i == 0 && fields.first().map(|f| f.as_str()) == Some("title") {
                continue;
            }
            if fields.len() >= 3 {
                let get = |idx: usize| fields.get(idx).cloned().unwrap_or_default();
                let now = current_timestamp();
                self.entries.push(Entry {
                    id: generate_id(),
                    title: get(0),
                    username: get(1),
                    password: get(2),
                    url: get(3),
                    notes: get(4),
                    tags: get(5),
                    totp_secret: get(6),
                    created: now,
                    modified: now,
                });
                count += 1;
            }
        }
        count
    }
}

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(c);
            }
        } else {
            if c == '"' {
                in_quotes = true;
            } else if c == ',' {
                fields.push(current);
                current = String::new();
            } else {
                current.push(c);
            }
        }
    }
    fields.push(current);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tempdir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("infvault-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_vault_roundtrip() {
        let dir = tempdir();
        let path = dir.join("vault.enc");
        let password = "SecurePassword123!";

        let mut vault = Vault::default();
        vault.entries.push(Entry {
            id: generate_id(),
            title: "GitHub".into(),
            username: "user@example.com".into(),
            password: "secretpassword".into(),
            url: "https://github.com".into(),
            notes: "Test notes with spaces and\nnewlines".into(),
            tags: "dev,git".into(),
            totp_secret: "JBSWY3DPEHPK3PXP".into(),
            created: current_timestamp(),
            modified: current_timestamp(),
        });

        vault.save_to(&path, password).unwrap();
        assert!(path.exists());

        let unlocked = unlock_from(&path, password).unwrap();
        assert_eq!(vault, unlocked);

        assert!(matches!(
            unlock_from(&path, "WrongPassword123!"),
            Err(VaultError::WrongPassword)
        ));
    }

    #[test]
    fn test_tamper() {
        let dir = tempdir();
        let path = dir.join("vault.enc");
        let password = "SecurePassword123!";

        let vault = Vault::default();
        vault.save_to(&path, password).unwrap();

        let mut bytes = fs::read(&path).unwrap();
        let len = bytes.len();
        bytes[len - 1] ^= 0xff;
        fs::write(&path, bytes).unwrap();

        assert!(matches!(
            unlock_from(&path, password),
            Err(VaultError::WrongPassword)
        ));
    }

    #[test]
    fn test_generators() {
        let pwd = generate_password(16, true, true, true, true);
        assert_eq!(pwd.len(), 16);
        let (score, _) = strength(&pwd);
        assert!(score >= 3);

        let phrase = generate_passphrase(4);
        assert!(phrase.contains('-'));
    }

    #[test]
    fn test_totp() {
        let secret = "JBSWY3DPEHPK3PXP";
        let (code, remaining) = totp_code(secret, 59).unwrap();
        assert_eq!(code.len(), 6);
        assert!(remaining <= 30);
    }

    #[test]
    fn test_csv_roundtrip() {
        let mut vault = Vault::default();
        vault.entries.push(Entry {
            id: generate_id(),
            title: "Test, Inc.".into(),
            username: "user".into(),
            password: "pwd".into(),
            url: "http://test.com".into(),
            notes: "Notes with \"quotes\" and\nnewline".into(),
            tags: "tag1".into(),
            totp_secret: "".into(),
            created: 0,
            modified: 0,
        });

        let csv = vault.export_csv();
        let mut vault2 = Vault::default();
        let imported = vault2.import_csv(&csv);
        assert_eq!(imported, 1);
        assert_eq!(vault.entries[0].title, vault2.entries[0].title);
        assert_eq!(vault.entries[0].notes, vault2.entries[0].notes);
    }
}
