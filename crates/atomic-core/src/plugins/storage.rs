//! What plugins keep: a map in memory, and a file every change is appended to, unless it is only to last until the server
//! stops.

use crate::disk::{Disk, replace};
use atomic_plugin_api::{Error, ErrorCode, Stored};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const KEY_LIMIT: usize = 256;
pub const VALUE_LIMIT: usize = 1 << 20;

/// A line of the file: everything that changed at once.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry<'a> {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    set: BTreeMap<Cow<'a, str>, Cow<'a, Value>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    remove: Vec<Cow<'a, str>>,
}

/// How much may be added to a file before it is looked at whether most of it is of no use any more.
const TIDY: usize = 32 << 20;

#[derive(Default)]
struct Values {
    all: BTreeMap<String, (Value, u64)>,
    /// Version of the last change.
    version: u64,
    /// Bytes in the file, and how many of them there were when it was written anew.
    size: usize,
    fresh: usize,
}

pub struct Storage {
    file: Option<(PathBuf, Arc<Disk>)>,
    values: Mutex<Values>,
}

/// A line for every value.
fn whole_file(all: &BTreeMap<String, (Value, u64)>) -> String {
    let mut out = String::new();
    for (key, (value, _)) in all {
        let entry = Entry { set: [(Cow::from(key), Cow::Borrowed(value))].into(), remove: Vec::new() };
        out += &serde_json::to_string(&entry).expect("plain data");
        out.push('\n');
    }
    out
}

impl Storage {
    /// Read the file. One that has much more in it than is left is written anew.
    pub fn open(path: &Path, disk: Arc<Disk>) -> Result<Self, String> {
        let text = match std::fs::read(path) {
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut values = Values { version: 1, ..Values::default() };
        // When the power went out while a line was written, it has no end, and never happened.
        let whole = text.rfind('\n').map_or("", |end| &text[..=end]);
        for (number, line) in whole.lines().enumerate() {
            let entry: Entry =
                serde_json::from_str(line).map_err(|e| format!("{}: line {}: {e}", path.display(), number + 1))?;
            for (key, value) in entry.set {
                values.all.insert(key.into_owned(), (value.into_owned(), 1));
            }
            entry.remove.iter().for_each(|key| drop(values.all.remove(key.as_ref())));
        }
        if whole.len() < text.len() {
            tracing::warn!("{}: dropped an unfinished change at the end", path.display());
        }
        let fresh = whole_file(&values.all);
        (values.size, values.fresh) = (text.len(), fresh.len());
        if whole.len() < text.len() || text.len() > 2 * fresh.len() + 4096 {
            replace(path, fresh.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
            values.size = fresh.len();
        }
        Ok(Self { file: Some((path.into(), disk)), values: Mutex::new(values) })
    }

    /// One that is gone with the server.
    pub fn in_memory() -> Self {
        Self { file: None, values: Mutex::new(Values { version: 1, ..Values::default() }) }
    }

    pub fn get(&self, keys: &[String]) -> Vec<Stored> {
        let values = self.values.lock();
        let one = |key| {
            values.all.get(key).map_or_else(Stored::default, |(v, version)| Stored { value: Some(v.clone()), version: *version })
        };
        keys.iter().map(one).collect()
    }

    pub fn list(&self, prefix: &str, after: Option<&str>, limit: usize) -> Vec<String> {
        let values = self.values.lock();
        let from = after.filter(|a| *a >= prefix).unwrap_or(prefix);
        let keys = values.all.range(from.to_string()..).map(|(k, _)| k);
        keys.take_while(|k| k.starts_with(prefix)).filter(|k| Some(k.as_str()) != after).take(limit).cloned().collect()
    }

    pub fn commit(&self, expect: &[(String, u64)], write: Vec<(String, Option<Value>)>) -> Result<(), Error> {
        for (key, value) in &write {
            if key.is_empty() || key.len() > KEY_LIMIT {
                return Err(Error::new(ErrorCode::Invalid, format!("A key has 1 to {KEY_LIMIT} bytes")));
            }
            if value.as_ref().is_some_and(|v| serde_json::to_vec(v).map_or(0, |v| v.len()) > VALUE_LIMIT) {
                return Err(Error::new(ErrorCode::Invalid, format!("The value of {key} is larger than 1 MiB. Use several keys")));
            }
        }
        let mut values = self.values.lock();
        if expect.iter().any(|(key, version)| values.all.get(key).map_or(0, |v| v.1) != *version) {
            return Err(Error::new(ErrorCode::Conflict, "Somebody else changed it in the meantime"));
        }
        if write.is_empty() {
            return Ok(());
        }
        let line = self.file.is_some().then(|| {
            let mut entry = Entry::default();
            for (key, value) in &write {
                match value {
                    Some(value) => drop(entry.set.insert(Cow::from(key), Cow::Borrowed(value))),
                    None => entry.remove.push(Cow::from(key)),
                }
            }
            let mut line = serde_json::to_vec(&entry).expect("plain data");
            line.push(b'\n');
            line
        });
        values.version += 1;
        let version = values.version;
        for (key, value) in write {
            match value {
                Some(value) => drop(values.all.insert(key, (value, version))),
                None => drop(values.all.remove(&key)),
            }
        }
        // While the lock is held, so that the file has the changes in the same order.
        if let (Some((path, disk)), Some(line)) = (&self.file, line) {
            values.size += line.len();
            disk.append(path, line);
            // Most of it is of no use any more, which only a server that runs for weeks gets to see.
            if values.size > TIDY + 4 * values.fresh {
                let fresh = whole_file(&values.all);
                (values.size, values.fresh) = (fresh.len(), fresh.len());
                disk.replace(path, fresh.into_bytes());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(key: &str, value: i32) -> (String, Option<Value>) {
        (key.into(), Some(value.into()))
    }

    #[test]
    fn changes_last_and_conflicts_are_noticed() {
        let path = std::env::temp_dir().join(format!("atomic-storage-{}.jsonl", uuid::Uuid::new_v4()));
        let disk = Arc::new(Disk::start().unwrap());
        let open = || Storage::open(&path, disk.clone()).unwrap();
        let s = open();
        let version = |s: &Storage, k: &str| s.get(&[k.into()])[0].version;
        s.commit(&[("a".into(), 0)], vec![put("a", 1), put("b/2", 2), put("b/1", 3)]).unwrap();
        assert_eq!(s.commit(&[("a".into(), 0)], vec![put("a", 9)]).unwrap_err().code, ErrorCode::Conflict);
        let seen = version(&s, "a");
        s.commit(&[("a".into(), seen)], vec![put("a", 2), ("b/2".into(), None)]).unwrap();
        assert!(s.commit(&[("a".into(), seen)], vec![put("b/1", 9)]).is_err());
        // Something that came and went is not what was read before.
        s.commit(&[], vec![("a".into(), None)]).unwrap();
        assert!(s.commit(&[("a".into(), seen)], vec![]).is_err());
        s.commit(&[], vec![put("a", 2), put("b/3", 4), put("c", 1)]).unwrap();
        assert_eq!(s.list("b/", None, 9), ["b/1", "b/3"]);
        assert_eq!(s.list("b/", Some("b/1"), 9), ["b/3"]);
        assert_eq!(s.list("b/", None, 1), ["b/1"]);
        disk.settle();
        let again = open();
        assert_eq!(again.get(&["a".into(), "b/1".into(), "b/2".into()]).iter().map(|s| s.value.clone()).collect::<Vec<_>>(), [
            Some(2.into()),
            Some(3.into()),
            None
        ]);

        // The power goes out in the middle of a line.
        let mut text = std::fs::read_to_string(&path).unwrap();
        text += r#"{"set":{"a":100"#;
        std::fs::write(&path, &text).unwrap();
        let again = open();
        assert_eq!(again.get(&["a".into()])[0].value, Some(2.into()));
        again.commit(&[], vec![put("a", 3)]).unwrap();
        disk.settle();
        assert_eq!(open().get(&["a".into()])[0].value, Some(3.into()));

        std::fs::write(&path, "nonsense\n{}\n").unwrap();
        assert!(Storage::open(&path, disk.clone()).err().unwrap().contains("line 1"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn memory_works_like_a_file() {
        let s = Storage::in_memory();
        s.commit(&[("a".into(), 0)], vec![put("a", 1)]).unwrap();
        assert!(s.commit(&[("a".into(), 0)], vec![put("a", 2)]).is_err());
        assert_eq!((s.get(&["a".into()])[0].value.clone(), s.list("", None, 9)), (Some(1.into()), vec!["a".to_string()]));
    }

    #[test]
    fn many_threads_lose_nothing() {
        let path = std::env::temp_dir().join(format!("atomic-storage-{}.jsonl", uuid::Uuid::new_v4()));
        let disk = Arc::new(Disk::start().unwrap());
        let s = Storage::open(&path, disk.clone()).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..500 {
                        loop {
                            let seen = s.get(&["n".into()]).remove(0);
                            let n = seen.value.as_ref().and_then(Value::as_i64).unwrap_or(0) as i32;
                            if s.commit(&[("n".into(), seen.version)], vec![put("n", n + 1)]).is_ok() {
                                break;
                            }
                        }
                    }
                });
            }
        });
        disk.settle();
        assert_eq!(Storage::open(&path, disk).unwrap().get(&["n".into()])[0].value, Some(2000.into()));
        assert!(std::fs::read_to_string(&path).unwrap().lines().count() == 1, "written anew");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn limits() {
        let path = std::env::temp_dir().join(format!("atomic-storage-{}.jsonl", uuid::Uuid::new_v4()));
        let s = Storage::open(&path, Arc::new(Disk::start().unwrap())).unwrap();
        assert!(s.commit(&[], vec![put("", 1)]).is_err() && s.commit(&[], vec![put(&"k".repeat(257), 1)]).is_err());
        assert!(s.commit(&[], vec![("k".into(), Some("x".repeat(VALUE_LIMIT).into()))]).is_err());
    }
}
