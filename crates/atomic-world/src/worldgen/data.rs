//! Embedded vanilla worldgen datapack (`tools/gen_worldgen_pack.py`), decoded once per process and
//! shared by every tenant. Ids are stored without the `minecraft:` prefix.

use rustc_hash::FxHashMap;
use serde_json::Value;
use std::io::Read;
use std::sync::OnceLock;

static PACK: &[u8] = include_bytes!("data/worldgen.bin");

/// Split an archive of `(u16 path length, path, u32 length, bytes)` records.
pub(super) fn unpack(raw: &[u8]) -> Vec<(&str, &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let n = u16::from_le_bytes([raw[i], raw[i + 1]]) as usize;
        i += 2;
        let path = std::str::from_utf8(&raw[i..i + n]).expect("pack path");
        i += n;
        let m = u32::from_le_bytes(raw[i..i + 4].try_into().unwrap()) as usize;
        i += 4;
        out.push((path, &raw[i..i + m]));
        i += m;
    }
    out
}

pub(super) fn inflate(bytes: &[u8]) -> Vec<u8> {
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(bytes)
        .read_to_end(&mut raw)
        .expect("embedded worldgen pack");
    raw
}

fn pack() -> &'static FxHashMap<String, Value> {
    static P: OnceLock<FxHashMap<String, Value>> = OnceLock::new();
    P.get_or_init(|| {
        unpack(&inflate(PACK))
            .into_iter()
            .map(|(k, v)| {
                (
                    k.to_string(),
                    serde_json::from_slice(v).expect("worldgen json"),
                )
            })
            .collect()
    })
}

/// Datapack file by path relative to `data/minecraft` (`"worldgen/noise/surface"`).
pub fn get(path: &str) -> Option<&'static Value> {
    pack().get(path)
}

pub fn require(path: &str) -> &'static Value {
    get(path).unwrap_or_else(|| panic!("missing worldgen data {path}"))
}

/// All entries below a directory as `(name, value)`, sorted by name.
pub fn list(dir: &str) -> Vec<(&'static str, &'static Value)> {
    let mut v: Vec<_> = pack()
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix(dir)?.strip_prefix('/')?, v)))
        .collect();
    v.sort_by_key(|e| e.0);
    v
}

pub fn strip(s: &str) -> &str {
    s.strip_prefix("minecraft:").unwrap_or(s)
}

/// Expand a registry tag (`tags/<dir>/<name>`) into its entries, resolving nested tags in order.
pub fn tag_entries(dir: &str, name: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    if let Some(vals) = get(&format!("tags/{dir}/{name}")).and_then(|v| v["values"].as_array()) {
        for v in vals {
            let s = v.as_str().or_else(|| v["id"].as_str()).unwrap_or("");
            match s.strip_prefix('#') {
                Some(t) => {
                    for e in tag_entries(dir, strip(t)) {
                        if !out.contains(&e) {
                            out.push(e);
                        }
                    }
                }
                None if !out.contains(&strip(s)) => out.push(strip(s)),
                None => {}
            }
        }
    }
    out
}

/// A `HolderSet`: a `#tag`, one id or a list of ids.
pub fn holder_set(dir: &str, v: &'static Value) -> Vec<&'static str> {
    match v {
        Value::String(s) => match s.strip_prefix('#') {
            Some(t) => tag_entries(dir, strip(t)),
            None => vec![strip(s)],
        },
        Value::Array(a) => a.iter().flat_map(|e| holder_set(dir, e)).collect(),
        _ => Vec::new(),
    }
}

/// `BlockState.CODEC`: `{"Name": id, "Properties": {..}}`.
pub fn block_state(v: &Value) -> u16 {
    let name = strip(v["Name"].as_str().unwrap_or("air"));
    let mut st = atomic_data::default_state_by_name(name).unwrap_or(0);
    if let Some(props) = v["Properties"].as_object() {
        for (k, val) in props {
            if let Some(s) = val.as_str() {
                st = atomic_data::block_state::with_property(st, k, s).unwrap_or(st);
            }
        }
    }
    st
}

pub fn f64_of(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

pub fn f32_of(v: &Value) -> f32 {
    f64_of(v) as f32
}

pub fn i32_of(v: &Value) -> i32 {
    v.as_i64().unwrap_or_else(|| f64_of(v) as i64) as i32
}

pub fn str_of(v: &'static Value) -> &'static str {
    strip(v.as_str().unwrap_or(""))
}
