//! Embedded gameplay part of the vanilla datapack (`tools/gen_vanilla_pack.py`): loot tables,
//! enchantments and their tags. Files are parsed one by one when first needed.

use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::io::Read;
use std::sync::OnceLock;

static PACK: &[u8] = include_bytes!("data/vanilla.bin");

fn raw() -> &'static FxHashMap<&'static str, &'static [u8]> {
    static P: OnceLock<FxHashMap<&'static str, &'static [u8]>> = OnceLock::new();
    P.get_or_init(|| {
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(PACK).read_to_end(&mut raw).expect("embedded vanilla pack");
        let raw: &'static [u8] = Box::leak(raw.into_boxed_slice());
        let mut out = FxHashMap::default();
        let mut i = 0;
        while i < raw.len() {
            let n = u16::from_le_bytes([raw[i], raw[i + 1]]) as usize;
            let path = std::str::from_utf8(&raw[i + 2..i + 2 + n]).expect("pack path");
            i += 2 + n;
            let m = u32::from_le_bytes(raw[i..i + 4].try_into().unwrap()) as usize;
            out.insert(path, &raw[i + 4..i + 4 + m]);
            i += 4 + m;
        }
        out
    })
}

/// File by path relative to `data/minecraft`, without extension.
pub fn get(path: &str) -> Option<&'static Value> {
    static V: OnceLock<Mutex<FxHashMap<&'static str, &'static Value>>> = OnceLock::new();
    let (k, b) = raw().get_key_value(path)?;
    let mut m = V.get_or_init(Default::default).lock();
    Some(m.entry(k).or_insert_with(|| Box::leak(Box::new(serde_json::from_slice(b).expect("vanilla json")))))
}

pub fn require(path: &str) -> &'static Value {
    get(path).unwrap_or_else(|| panic!("missing vanilla data {path}"))
}

/// Names below a directory (`loot_table/`), sorted.
pub fn list(dir: &str) -> Vec<&'static str> {
    let mut v: Vec<_> = raw().keys().filter_map(|k| k.strip_prefix(dir)).collect();
    v.sort_unstable();
    v
}

/// Entries of `tags/<registry>/<name>` in order, nested tags resolved.
pub fn tag(registry: &str, name: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let vals = get(&format!("tags/{registry}/{name}")).and_then(|v| v["values"].as_array());
    for v in vals.into_iter().flatten() {
        let s = v.as_str().or_else(|| v["id"].as_str()).unwrap_or("");
        let l = match s.strip_prefix('#') {
            Some(t) => tag(registry, t),
            None => vec![s],
        };
        for e in l {
            if !out.contains(&e) {
                out.push(e);
            }
        }
    }
    out
}
