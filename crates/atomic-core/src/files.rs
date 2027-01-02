//! Sandboxed Per-Tenant File Manager (Pterodactyl parity).
//!
//! - Strictly confines every operation inside `<data_dir>/tenants/<safe_host>/`.
//! - Rejects `..`, null bytes, drive prefixes, and `.atomic` internal metadata directory access.
//! - Lazily seeds standard Minecraft server files (`server.properties`, `eula.txt`, `ops.json`,
//!   `whitelist.json`, `banned-players.json`, `plugins/`, `datapacks/`, `logs/latest.log`) on first access.
//! - Syncs `server.properties` edits bidirectionally with `PersistedTenantMeta` & `TenantSettings`.

use crate::panel::{tenant_root_dir, TenantSettings};
use atomic_storage::PersistedTenantMeta;
use serde::Serialize;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const MAX_TEXT_FILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_UPLOAD_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub is_editable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirListing {
    pub path: String,
    pub entries: Vec<FileEntry>,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileContentResponse {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub content: String,
    pub is_binary: bool,
}

/// Strictly resolve a user-supplied relative path inside `tenant_root`.
/// Blocks path traversal (`..`), absolute paths, drive prefixes, null bytes, and `.atomic`.
pub fn resolve_sandboxed_path(root: &Path, rel: &str) -> Result<(PathBuf, String), String> {
    if rel.contains('\0') {
        return Err("invalid null byte in path".into());
    }
    let normalized = rel.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/').trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok((root.to_path_buf(), String::new()));
    }

    let mut clean_parts: Vec<String> = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_string_lossy().to_string();
                if s.is_empty() || s == "." || s == ".." {
                    return Err("invalid path component".into());
                }
                // Protect internal hypervisor metadata folder
                if clean_parts.is_empty() && s == ".atomic" {
                    return Err("access to .atomic is restricted".into());
                }
                clean_parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("path traversal blocked".into());
            }
        }
    }

    let mut full = root.to_path_buf();
    for part in &clean_parts {
        full.push(part);
    }
    let rel_clean = clean_parts.join("/");
    Ok((full, rel_clean))
}

/// Render standard Minecraft `server.properties` from tenant metadata & settings.
pub fn render_server_properties(meta: &PersistedTenantMeta, s: &TenantSettings) -> String {
    let gm_str = match meta.gamemode {
        0 => "survival",
        1 => "creative",
        2 => "adventure",
        3 => "spectator",
        _ => "creative",
    };
    let diff_str = match s.difficulty {
        0 => "peaceful",
        1 => "easy",
        2 => "normal",
        3 => "hard",
        _ => "normal",
    };
    format!(
        "# AtomicMC server.properties ({host})\n\
motd={motd}\n\
gamemode={gm}\n\
difficulty={diff}\n\
max-players={mp}\n\
level-seed={seed}\n\
view-distance={vd}\n\
pvp={pvp}\n\
hardcore={hc}\n\
allow-flight={af}\n\
white-list={wl}\n\
spawn-protection={sp}\n\
enable-command-block={ecb}\n\
spawn-monsters={sm}\n\
spawn-animals={sa}\n\
allow-nether={an}\n\
online-mode={om}\n\
atomic-hibernate-grace-seconds={hg}\n\
atomic-ambient-mobs={am}\n\
atomic-hunger={hu}\n",
        host = meta.host,
        motd = meta.motd,
        gm = gm_str,
        diff = diff_str,
        mp = meta.max_players,
        seed = meta.seed,
        vd = s.view_distance,
        pvp = s.pvp,
        hc = s.hardcore,
        af = s.allow_flight,
        wl = s.whitelist_enabled,
        sp = s.spawn_protection,
        ecb = s.enable_command_block,
        sm = s.spawn_monsters,
        sa = s.spawn_animals,
        an = s.allow_nether,
        om = s.online_mode,
        hg = s.hibernate_after_secs,
        am = s.ambient_mobs,
        hu = s.hunger,
    )
}

/// Parse edited `server.properties` back into metadata + settings updates!
pub fn apply_server_properties_text(
    text: &str,
    meta: &mut PersistedTenantMeta,
    s: &mut TenantSettings,
) {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "motd" => meta.motd = val.to_string(),
            "max-players" => {
                if let Ok(n) = val.parse::<u16>() {
                    meta.max_players = n.clamp(1, 1000);
                }
            }
            "gamemode" => {
                meta.gamemode = match val.to_ascii_lowercase().as_str() {
                    "0" | "survival" => 0,
                    "1" | "creative" => 1,
                    "2" | "adventure" => 2,
                    "3" | "spectator" => 3,
                    _ => meta.gamemode,
                };
            }
            "difficulty" => {
                s.difficulty = match val.to_ascii_lowercase().as_str() {
                    "0" | "peaceful" => 0,
                    "1" | "easy" => 1,
                    "2" | "normal" => 2,
                    "3" | "hard" => 3,
                    _ => s.difficulty,
                };
            }
            "view-distance" => {
                if let Ok(n) = val.parse::<i32>() {
                    s.view_distance = n.clamp(2, 16);
                }
            }
            "pvp" => s.pvp = val == "true",
            "hardcore" => s.hardcore = val == "true",
            "allow-flight" => s.allow_flight = val == "true",
            "white-list" => s.whitelist_enabled = val == "true",
            "spawn-protection" => {
                if let Ok(n) = val.parse::<u16>() {
                    s.spawn_protection = n;
                }
            }
            "enable-command-block" => s.enable_command_block = val == "true",
            "spawn-monsters" => s.spawn_monsters = val == "true",
            "spawn-animals" => s.spawn_animals = val == "true",
            "allow-nether" => s.allow_nether = val == "true",
            "online-mode" => s.online_mode = val == "true",
            "atomic-hibernate-grace-seconds" => {
                if let Ok(n) = val.parse::<u64>() {
                    s.hibernate_after_secs = n.clamp(0, 86_400);
                }
            }
            "atomic-ambient-mobs" => s.ambient_mobs = val == "true",
            "atomic-hunger" => s.hunger = val == "true",
            _ => {}
        }
    }
}

/// Lazily materialize standard Minecraft server files inside `<data_dir>/tenants/<host>/`
/// the first time the file manager is opened for a tenant.
pub fn ensure_tenant_files_seeded(
    data_dir: &Path,
    meta: &PersistedTenantMeta,
    settings: &TenantSettings,
) -> std::io::Result<PathBuf> {
    let root = tenant_root_dir(data_dir, &meta.host);
    fs::create_dir_all(&root)?;
    fs::create_dir_all(root.join("plugins"))?;
    fs::create_dir_all(root.join("datapacks"))?;
    fs::create_dir_all(root.join("logs"))?;

    let props = root.join("server.properties");
    if !props.exists() {
        fs::write(&props, render_server_properties(meta, settings))?;
    }
    let eula = root.join("eula.txt");
    if !eula.exists() {
        fs::write(&eula, "eula=true\n")?;
    }
    for name in ["ops.json", "whitelist.json", "banned-players.json"] {
        let p = root.join(name);
        if !p.exists() {
            fs::write(&p, "[]\n")?;
        }
    }
    let log = root.join("logs").join("latest.log");
    if !log.exists() {
        fs::write(
            &log,
            format!(
                "[AtomicMC] Virtual world {} initialized (seed={}, CoW delta store)\n",
                meta.host, meta.seed
            ),
        )?;
    }
    Ok(root)
}

pub fn write_synced_properties(
    data_dir: &Path,
    meta: &PersistedTenantMeta,
    settings: &TenantSettings,
) -> std::io::Result<()> {
    let root = tenant_root_dir(data_dir, &meta.host);
    if root.exists() {
        fs::write(
            root.join("server.properties"),
            render_server_properties(meta, settings),
        )?;
    }
    Ok(())
}

fn is_text_editable(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    for ext in [
        ".properties",
        ".json",
        ".yml",
        ".yaml",
        ".toml",
        ".txt",
        ".log",
        ".md",
        ".cfg",
        ".conf",
        ".ini",
        ".mcmeta",
        ".mcfunction",
        ".sh",
        ".bat",
        ".env",
        ".csv",
        ".xml",
    ] {
        if lower.ends_with(ext) {
            return true;
        }
    }
    !lower.contains('.')
}

pub fn list_directory(root: &Path, rel: &str) -> Result<DirListing, String> {
    let (target, rel_clean) = resolve_sandboxed_path(root, rel)?;
    if !target.exists() {
        return Err("directory not found".into());
    }
    if !target.is_dir() {
        return Err("path is not a directory".into());
    }
    let mut entries = Vec::new();
    let rd = fs::read_dir(&target).map_err(|e| e.to_string())?;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if rel_clean.is_empty() && name == ".atomic" {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = meta.is_dir();
        let size = if is_dir { 0 } else { meta.len() };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry_path = if rel_clean.is_empty() {
            name.clone()
        } else {
            format!("{rel_clean}/{name}")
        };
        entries.push(FileEntry {
            is_editable: !is_dir && is_text_editable(&name),
            name,
            path: entry_path,
            is_dir,
            size,
            modified,
        });
    }
    // Folders first, then alphabetical
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    let total_bytes = dir_total_bytes(root);
    Ok(DirListing {
        path: rel_clean,
        entries,
        total_bytes,
    })
}

pub fn read_text_file(root: &Path, rel: &str) -> Result<FileContentResponse, String> {
    let (target, rel_clean) = resolve_sandboxed_path(root, rel)?;
    if !target.is_file() {
        return Err("file not found".into());
    }
    let meta = fs::metadata(&target).map_err(|e| e.to_string())?;
    if meta.len() as usize > MAX_TEXT_FILE_BYTES {
        return Err("file exceeds 2 MB editor limit".into());
    }
    let bytes = fs::read(&target).map_err(|e| e.to_string())?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    match String::from_utf8(bytes) {
        Ok(content) => Ok(FileContentResponse {
            path: rel_clean,
            name,
            size: meta.len(),
            content,
            is_binary: false,
        }),
        Err(_) => Ok(FileContentResponse {
            path: rel_clean,
            name,
            size: meta.len(),
            content: String::new(),
            is_binary: true,
        }),
    }
}

pub fn read_raw_file(root: &Path, rel: &str) -> Result<(String, Vec<u8>), String> {
    let (target, _) = resolve_sandboxed_path(root, rel)?;
    if !target.is_file() {
        return Err("file not found".into());
    }
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download.bin".into());
    let bytes = fs::read(&target).map_err(|e| e.to_string())?;
    Ok((name, bytes))
}

pub fn write_text_file(root: &Path, rel: &str, content: &str) -> Result<String, String> {
    if content.len() > MAX_TEXT_FILE_BYTES {
        return Err("content exceeds 2 MB limit".into());
    }
    let (target, rel_clean) = resolve_sandboxed_path(root, rel)?;
    if rel_clean.is_empty() {
        return Err("cannot write to root directory".into());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&target, content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(rel_clean)
}

pub fn write_binary_file_b64(root: &Path, rel: &str, b64: &str) -> Result<(String, usize), String> {
    let bytes = decode_base64(b64)?;
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err("upload exceeds 16 MB limit".into());
    }
    let (target, rel_clean) = resolve_sandboxed_path(root, rel)?;
    if rel_clean.is_empty() {
        return Err("missing target filename".into());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&target, &bytes).map_err(|e| e.to_string())?;
    Ok((rel_clean, bytes.len()))
}

pub fn create_directory(root: &Path, rel: &str) -> Result<String, String> {
    let (target, rel_clean) = resolve_sandboxed_path(root, rel)?;
    if rel_clean.is_empty() {
        return Err("missing folder name".into());
    }
    fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    Ok(rel_clean)
}

pub fn rename_entry(root: &Path, from: &str, to: &str) -> Result<(String, String), String> {
    let (src, src_clean) = resolve_sandboxed_path(root, from)?;
    let (dst, dst_clean) = resolve_sandboxed_path(root, to)?;
    if src_clean.is_empty() || dst_clean.is_empty() {
        return Err("invalid rename path".into());
    }
    if !src.exists() {
        return Err("source not found".into());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::rename(&src, &dst).map_err(|e| e.to_string())?;
    Ok((src_clean, dst_clean))
}

pub fn copy_entry(root: &Path, from: &str, to: &str) -> Result<(String, String), String> {
    let (src, src_clean) = resolve_sandboxed_path(root, from)?;
    let (dst, dst_clean) = resolve_sandboxed_path(root, to)?;
    if !src.is_file() {
        return Err("only files can be duplicated".into());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(&src, &dst).map_err(|e| e.to_string())?;
    Ok((src_clean, dst_clean))
}

pub fn delete_entry(root: &Path, rel: &str) -> Result<String, String> {
    let (target, rel_clean) = resolve_sandboxed_path(root, rel)?;
    if rel_clean.is_empty() {
        return Err("cannot delete root directory".into());
    }
    if !target.exists() {
        return Err("path not found".into());
    }
    if target.is_dir() {
        fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
    } else {
        fs::remove_file(&target).map_err(|e| e.to_string())?;
    }
    Ok(rel_clean)
}

pub fn dir_total_bytes(root: &Path) -> u64 {
    let mut sum = 0u64;
    let Ok(rd) = fs::read_dir(root) else {
        return 0;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        if name == ".atomic" {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            sum += dir_total_bytes(&p);
        } else if let Ok(m) = e.metadata() {
            sum += m.len();
        }
    }
    sum
}

/// Clean, zero-dependency RFC 4648 base64 decoder for binary file uploads.
pub fn encode_base64(input: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for l in input.chunks(3) {
        let n = l.iter().fold(0u32, |a, b| a << 8 | *b as u32) << (8 * (3 - l.len()));
        for i in 0..4 {
            out.push(if i <= l.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err("invalid base64 character".into()),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_traversal_is_blocked() {
        let root = Path::new("/tmp/tenant_a");
        assert!(resolve_sandboxed_path(root, "../secret").is_err());
        assert!(resolve_sandboxed_path(root, "plugins/../../etc/passwd").is_err());
        assert!(resolve_sandboxed_path(root, ".atomic/settings.json").is_err());
        assert!(resolve_sandboxed_path(root, "plugins/myplugin.yml").is_ok());
    }

    #[test]
    fn base64_decode_roundtrip() {
        assert_eq!(decode_base64("SGVsbG8gQXRvbWljTUMh").unwrap(), b"Hello AtomicMC!");
    }
}
