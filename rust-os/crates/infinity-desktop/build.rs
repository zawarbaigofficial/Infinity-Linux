// The shining-blue File Manager icon and the fixed terminal icon ship as
// base64 text (assets/*.png.b64) because the snapshot push route used for
// this repo is UTF-8-only and cannot carry binary PNGs. Decode them here
// so the shell embeds the exact artwork; build-live-iso.sh does the same
// for the hicolor copies. Regenerate with: base64 -w76 icon.png > icon.png.b64
use std::fs;
use std::path::Path;

fn process_file(name: &str, out_dir: &str) {
    let in_path = format!("assets/{}", name);
    println!("cargo:rerun-if-changed={}", in_path);
    
    let encoded = fs::read_to_string(&in_path).expect("Failed to read input file");
    let cleaned: String = encoded
        .chars()
        .filter(|&c| (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '+' || c == '/' || c == '=')
        .collect();

    let bytes = cleaned.as_bytes();
    let mut decoded = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let mut val: u32 = 0;
        let mut valid_chars = 0;
        let mut has_padding = false;

        for j in 0..4 {
            if i + j >= bytes.len() {
                break;
            }
            let c = bytes[i + j];
            if c == b'=' {
                has_padding = true;
                break;
            }
            let b = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => panic!("Invalid base64 character"),
            };
            val = (val << 6) | (b as u32);
            valid_chars += 1;
        }

        if valid_chars == 4 {
            decoded.push((val >> 16) as u8);
            decoded.push(((val >> 8) & 0xFF) as u8);
            decoded.push((val & 0xFF) as u8);
        } else if valid_chars == 3 {
            val <<= 6;
            decoded.push((val >> 16) as u8);
            decoded.push(((val >> 8) & 0xFF) as u8);
        } else if valid_chars == 2 {
            val <<= 12;
            decoded.push((val >> 16) as u8);
        } else if valid_chars == 0 && !has_padding {
            break;
        } else if valid_chars < 2 && has_padding {
            panic!("Invalid padding");
        }

        i += 4;
    }

    let out_path = Path::new(out_dir).join(name.strip_suffix(".b64").unwrap());
    fs::write(out_path, decoded).expect("Failed to write output file");
}

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    process_file("files.png.b64", &out_dir);
    process_file("infinity-terminal.png.b64", &out_dir);
}
