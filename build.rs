use std::fs;
use std::path::{Path, PathBuf};

const ICON_FILENAME: &str = "app.ico";
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

struct IcoPngEntry<'a> {
    width: u32,
    height: u32,
    bytes: &'a [u8],
}

fn main() {
    println!("cargo::rerun-if-changed={ICON_FILENAME}");

    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is always set by Cargo"),
    );
    let icon_path = manifest_dir.join(ICON_FILENAME);
    if !icon_path.is_file() {
        panic!(
            "Missing required application icon at '{}'. Place app.ico in the project root before building.",
            icon_path.display()
        );
    }

    let ico_bytes = fs::read(&icon_path).unwrap_or_else(|err| {
        panic!(
            "Failed to read application icon at '{}': {err}",
            icon_path.display()
        )
    });

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is always set by Cargo"));
    let png_entries = extract_png_entries(&ico_bytes, &icon_path);

    // Extract a single embedded PNG (preferring 256x256) for the cross-platform runtime window icon.
    let window_png = pick_window_png(&png_entries).unwrap_or_else(|| {
        panic!(
            "No embedded PNG image found inside '{}'. Expected PNG-encoded ICO entries.",
            icon_path.display()
        )
    });
    let runtime_icon_path = out_dir.join("app_icon.png");
    fs::write(&runtime_icon_path, window_png.bytes).unwrap_or_else(|err| {
        panic!(
            "Failed to write extracted runtime icon '{}': {err}",
            runtime_icon_path.display()
        )
    });

    #[cfg(target_os = "windows")]
    embed_windows_icon(&icon_path, &out_dir, &ico_bytes);

    #[cfg(target_os = "macos")]
    generate_macos_icns(&png_entries, &out_dir);

    #[cfg(target_os = "linux")]
    generate_linux_pngs(&png_entries, &out_dir);
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn extract_png_entries<'a>(ico: &'a [u8], icon_path: &Path) -> Vec<IcoPngEntry<'a>> {
    let reserved = read_u16_le(ico, 0).unwrap_or(1);
    let img_type = read_u16_le(ico, 2).unwrap_or(0);
    let count = read_u16_le(ico, 4).unwrap_or(0) as usize;
    if reserved != 0 || img_type != 1 || count == 0 {
        panic!(
            "Invalid ICO header in '{}'. Expected a standard Windows icon file.",
            icon_path.display()
        );
    }

    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let dir_off = 6 + i * 16;
        let Some(size) = read_u32_le(ico, dir_off + 8) else {
            continue;
        };
        let Some(data_off) = read_u32_le(ico, dir_off + 12) else {
            continue;
        };
        let start = data_off as usize;
        let Some(end) = start.checked_add(size as usize) else {
            continue;
        };
        let Some(payload) = ico.get(start..end) else {
            continue;
        };
        if payload.len() >= 24 && payload.starts_with(PNG_SIGNATURE) {
            let width = read_u32_be(payload, 16).unwrap_or(0);
            let height = read_u32_be(payload, 20).unwrap_or(0);
            if width > 0 && height > 0 {
                entries.push(IcoPngEntry {
                    width,
                    height,
                    bytes: payload,
                });
            }
        }
    }
    entries
}

fn pick_window_png<'a>(entries: &'a [IcoPngEntry<'a>]) -> Option<&'a IcoPngEntry<'a>> {
    entries
        .iter()
        .find(|e| e.width == 256 && e.height == 256)
        .or_else(|| {
            entries
                .iter()
                .filter(|e| e.width <= 256 && e.height <= 256)
                .max_by_key(|e| e.width * e.height)
        })
        .or_else(|| entries.iter().max_by_key(|e| e.width * e.height))
}

#[cfg(target_os = "windows")]
fn embed_windows_icon(icon_path: &Path, out_dir: &Path, ico_bytes: &[u8]) {
    // Only run winresource when targeting Windows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Some Windows resource compilers reject PNG entries larger than 256x256 inside an .ico.
    // Filter to standard <=256x256 entries when needed while keeping app.ico untouched.
    let rc_icon_path = build_rc_compatible_ico(icon_path, out_dir, ico_bytes);

    let mut res = winresource::WindowsResource::new();
    res.set_icon(&rc_icon_path.to_string_lossy());
    res.set("ProductName", "Kraljica");
    res.set("FileDescription", "Kraljica");
    res.compile().unwrap_or_else(|err| {
        panic!(
            "Failed to embed Windows executable icon from '{}': {err}",
            icon_path.display()
        )
    });
}

#[cfg(target_os = "windows")]
fn build_rc_compatible_ico(icon_path: &Path, out_dir: &Path, ico: &[u8]) -> PathBuf {
    let count = read_u16_le(ico, 4).unwrap_or(0) as usize;
    let mut kept_dirs: Vec<([u8; 16], &[u8])> = Vec::with_capacity(count);
    let mut filtered_any = false;

    for i in 0..count {
        let dir_off = 6 + i * 16;
        let Some(dir_slice) = ico.get(dir_off..dir_off + 16) else {
            continue;
        };
        let Some(size) = read_u32_le(ico, dir_off + 8) else {
            continue;
        };
        let Some(data_off) = read_u32_le(ico, dir_off + 12) else {
            continue;
        };
        let start = data_off as usize;
        let Some(end) = start.checked_add(size as usize) else {
            continue;
        };
        let Some(payload) = ico.get(start..end) else {
            continue;
        };
        if payload.len() >= 24 && payload.starts_with(PNG_SIGNATURE) {
            let width = read_u32_be(payload, 16).unwrap_or(0);
            let height = read_u32_be(payload, 20).unwrap_or(0);
            if width > 256 || height > 256 {
                filtered_any = true;
                continue;
            }
        }
        let mut entry = [0u8; 16];
        entry.copy_from_slice(dir_slice);
        kept_dirs.push((entry, payload));
    }

    if !filtered_any || kept_dirs.is_empty() {
        return icon_path.to_path_buf();
    }

    let mut rebuilt = Vec::new();
    rebuilt.extend_from_slice(&0u16.to_le_bytes());
    rebuilt.extend_from_slice(&1u16.to_le_bytes());
    rebuilt.extend_from_slice(&(kept_dirs.len() as u16).to_le_bytes());

    let mut next_offset = 6 + kept_dirs.len() * 16;
    for (mut entry, payload) in kept_dirs.iter().copied() {
        entry[8..12].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        entry[12..16].copy_from_slice(&(next_offset as u32).to_le_bytes());
        rebuilt.extend_from_slice(&entry);
        next_offset += payload.len();
    }
    for (_, payload) in kept_dirs {
        rebuilt.extend_from_slice(payload);
    }

    let out_path = out_dir.join("app_rc.ico");
    fs::write(&out_path, &rebuilt).unwrap_or_else(|err| {
        panic!(
            "Failed to write filtered Windows icon '{}': {err}",
            out_path.display()
        )
    });
    out_path
}

#[cfg(target_os = "macos")]
fn generate_macos_icns(entries: &[IcoPngEntry<'_>], out_dir: &Path) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let mut chunks: Vec<([u8; 4], &[u8])> = Vec::new();
    for entry in entries {
        if entry.width != entry.height {
            continue;
        }
        let ostype = match entry.width {
            16 => *b"icp4",
            32 => *b"icp5",
            64 => *b"icp6",
            128 => *b"ic07",
            256 => *b"ic08",
            512 => *b"ic09",
            1024 => *b"ic10",
            _ => continue,
        };
        chunks.push((ostype, entry.bytes));
    }

    if chunks.is_empty() {
        println!(
            "cargo::warning=No macOS-compatible PNG sizes found inside app.ico; skipping .icns generation."
        );
        return;
    }

    let total_len: usize = 8 + chunks.iter().map(|(_, p)| 8 + p.len()).sum::<usize>();
    let mut icns = Vec::with_capacity(total_len);
    icns.extend_from_slice(b"icns");
    icns.extend_from_slice(&(total_len as u32).to_be_bytes());
    for (ostype, png) in chunks {
        icns.extend_from_slice(&ostype);
        icns.extend_from_slice(&((8 + png.len()) as u32).to_be_bytes());
        icns.extend_from_slice(png);
    }

    let icns_path = out_dir.join("kraljica.icns");
    fs::write(&icns_path, icns).unwrap_or_else(|err| {
        panic!(
            "Failed to write generated macOS icon '{}': {err}",
            icns_path.display()
        )
    });
}

#[cfg(target_os = "linux")]
fn generate_linux_pngs(entries: &[IcoPngEntry<'_>], out_dir: &Path) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }

    if let Some(icon_256) = pick_window_png(entries) {
        let out_256 = out_dir.join("kraljica.png");
        fs::write(&out_256, icon_256.bytes).unwrap_or_else(|err| {
            panic!(
                "Failed to write generated Linux icon '{}': {err}",
                out_256.display()
            )
        });
    }
    if let Some(icon_512) = entries.iter().find(|e| e.width == 512 && e.height == 512) {
        let out_512 = out_dir.join("kraljica-512.png");
        fs::write(&out_512, icon_512.bytes).unwrap_or_else(|err| {
            panic!(
                "Failed to write generated Linux 512px icon '{}': {err}",
                out_512.display()
            )
        });
    }
}
