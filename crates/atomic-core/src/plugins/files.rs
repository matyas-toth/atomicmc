//! The folder of a plugin: what its owner keeps next to the `.wasm` for it to read.

use super::gone;
use super::serve::{invalid, ok};
use atomic_plugin_api::Error;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// All files of a plugin together, because they stay in memory.
const MOST: usize = 16 << 20;

#[derive(Default, Hash)]
pub struct Files(BTreeMap<String, Vec<u8>>);

fn walk(folder: &Path, at: &str, left: &mut usize, out: &mut BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("{}: {e}", folder.display());
    for entry in std::fs::read_dir(folder).map_err(bad)? {
        let entry = entry.map_err(bad)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if at.is_empty() { name } else { format!("{at}/{name}") };
        if entry.file_type().map_err(bad)?.is_dir() {
            walk(&entry.path(), &path, left, out)?;
            continue;
        }
        let bytes = std::fs::read(entry.path()).map_err(bad)?;
        *left = left
            .checked_sub(bytes.len())
            .ok_or_else(|| format!("{} has more than {} MiB for one plugin", folder.display(), MOST >> 20))?;
        out.insert(path, bytes);
    }
    Ok(())
}

/// What is in the folder that belongs to a `.wasm` file, which need not be there.
pub fn read(wasm: &Path, name: &str) -> Result<Files, String> {
    let folder = wasm.with_file_name(name);
    let mut out = BTreeMap::new();
    if folder.is_dir() {
        walk(&folder, "", &mut { MOST }, &mut out)?;
    }
    Ok(Files(out))
}

impl Files {
    pub(super) fn list(&self, prefix: &str) -> Vec<&String> {
        self.0.keys().filter(|k| k.starts_with(prefix)).collect()
    }

    pub(super) fn get(&self, path: &str, table: bool) -> Result<Value, Error> {
        let bytes =
            self.0.get(path).ok_or_else(|| gone(&format!("There is no file {path} in the folder of this plugin")))?;
        let text = std::str::from_utf8(bytes).map_err(|_| invalid(format!("{path} is not UTF-8")))?;
        if !table {
            return ok(text);
        }
        if path.ends_with(".json") {
            return serde_json::from_str(text).map_err(|e| invalid(format!("{path}: {e}")));
        }
        toml::from_str(text).map_err(|e: toml::de::Error| invalid(format!("{path}: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_reads_its_own_folder() {
        let root = std::env::temp_dir().join(format!("atomic-files-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("shop/fish")).unwrap();
        std::fs::write(root.join("shop/fish/a.toml"), "price = 5").unwrap();
        std::fs::write(root.join("shop/b.json"), "[1]").unwrap();
        std::fs::write(root.join("shop/c.toml"), "price = ").unwrap();
        let files = read(&root.join("shop.wasm"), "shop").unwrap();
        assert_eq!(files.list("fish/"), ["fish/a.toml"]);
        assert_eq!(files.get("fish/a.toml", true).unwrap()["price"], 5);
        assert_eq!(files.get("b.json", true).unwrap()[0], 1);
        assert_eq!(files.get("b.json", false).unwrap(), "[1]");
        assert!(files.get("c.toml", true).unwrap_err().message.starts_with("c.toml: "));
        assert!(files.get("../shop.wasm", false).is_err());
        assert!(read(&root.join("other.wasm"), "other").unwrap().list("").is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
