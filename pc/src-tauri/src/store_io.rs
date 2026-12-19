//! Reading and writing the small JSON files the host keeps (settings, the forward ledger).
//!
//! Two rules, in one place:
//!
//! - a save never leaves a half-written file: the data goes to a temporary file beside the
//!   target, is flushed to disk and renamed over it;
//! - a file that is there but cannot be used (not JSON, wrong shape, unreadable) is moved
//!   aside as `<name>.corrupt`, the caller continues with its defaults, and a notice is kept
//!   so the person is told what happened and where the old file went.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::event_log;

/// What became of a store when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded<T> {
    /// Read and understood.
    Value(T),
    /// There is no file yet: first run, or never saved.
    Missing,
    /// There was a file that could not be used. It was moved to `backup` when that worked.
    Recovered { reason: String, backup: Option<PathBuf> },
}

impl<T> Loaded<T> {
    /// The value, or the default when there was none or it could not be used.
    pub fn or_default(self) -> T
    where
        T: Default,
    {
        match self {
            Loaded::Value(value) => value,
            _ => T::default(),
        }
    }
}

/// One store that was replaced with defaults since the app started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreNotice {
    /// What the store holds, in words: "Remote input defaults".
    pub store: String,
    /// File name only; the folder is the app data folder.
    pub file: String,
    pub reason: String,
    /// Name of the copy that was kept, when one could be made.
    pub backup: Option<String>,
    pub at_ms: u64,
}

static NOTICES: Mutex<Vec<StoreNotice>> = Mutex::new(Vec::new());

/// The stores that were replaced with defaults since the app started, oldest first.
pub fn notices() -> Vec<StoreNotice> {
    NOTICES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Forgets the notices (after the person has read them).
pub fn clear_notices() {
    NOTICES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Records that `path` could not be used and was replaced with defaults: one line in the
/// event log (`store.recovered`) and one notice for the interface.
pub fn note_recovered(store: &str, path: &Path, reason: &str, backup: Option<&Path>) {
    let backup_name = backup.map(file_name);
    event_log::warning(
        None,
        "store.recovered",
        format!(
            "{store} ({}) could not be read: {reason}. Defaults are used.{}",
            file_name(path),
            backup_name.as_ref().map(|name| format!(" The old file was kept as {name}.")).unwrap_or_default()
        ),
    );
    let mut notices = NOTICES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // One notice per file is enough, and the list cannot grow without bound.
    notices.retain(|notice| notice.file != file_name(path));
    if notices.len() >= 32 {
        notices.remove(0);
    }
    notices.push(StoreNotice {
        store: store.to_string(),
        file: file_name(path),
        reason: reason.to_string(),
        backup: backup_name,
        at_ms: crate::device_store::now_ms(),
    });
}

/// Where the unusable copy of `path` is kept.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(".corrupt");
    path.with_file_name(name)
}

/// Moves an unusable file aside. Returns where it went, or `None` when it could not be moved
/// (it is then left in place and overwritten by the next save).
pub fn set_aside(path: &Path) -> Option<PathBuf> {
    let backup = backup_path(path);
    let _ = fs::remove_file(&backup);
    fs::rename(path, &backup).ok().map(|()| backup)
}

/// Reads a JSON store without side effects beyond moving an unusable file aside.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Loaded<T> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        // There, but not readable (permissions, a lock, a failing disk): nothing to move.
        Err(err) => return Loaded::Recovered { reason: format!("the file cannot be read ({err})"), backup: None },
    };
    // An empty file is what an interrupted write of the old, non-atomic kind left behind.
    if data.iter().all(u8::is_ascii_whitespace) {
        return Loaded::Recovered { reason: "the file is empty".to_string(), backup: set_aside(path) };
    }
    match serde_json::from_slice::<T>(&data) {
        Ok(value) => Loaded::Value(value),
        Err(err) => Loaded::Recovered { reason: format!("it is not valid ({err})"), backup: set_aside(path) },
    }
}

/// Reads a JSON store for use: an unusable file is moved aside, logged and noted, and the
/// default is returned in its place. `store` names it in words for the notice.
pub fn load_json<T: DeserializeOwned + Default>(store: &str, path: &Path) -> T {
    match read_json::<T>(path) {
        Loaded::Value(value) => value,
        Loaded::Missing => T::default(),
        Loaded::Recovered { reason, backup } => {
            note_recovered(store, path, &reason, backup.as_deref());
            T::default()
        }
    }
}

/// Writes `data` to `path` so that a reader sees the old content or the new, never a part.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|err| format!("Cannot create the folder {}: {err}", parent.display()))?;
    }
    let mut temp_name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = path.with_file_name(temp_name);
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    written.map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("Cannot save {}: {err}", file_name(path))
    })
}

/// Saves a value as pretty JSON, atomically.
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let payload = serde_json::to_vec_pretty(value).map_err(|err| format!("Cannot prepare {} for saving: {err}", file_name(path)))?;
    write_atomic(path, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Sample {
        name: String,
        count: u32,
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("uberdisplay-store-io-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_saved_value_reads_back_and_leaves_no_temporary_file() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("sample.json");
        let value = Sample { name: "desk".into(), count: 3 };
        save_json(&path, &value).unwrap();
        assert_eq!(read_json::<Sample>(&path), Loaded::Value(Sample { name: "desk".into(), count: 3 }));
        let names: Vec<String> = fs::read_dir(path.parent().unwrap()).unwrap().map(|entry| file_name(&entry.unwrap().path())).collect();
        assert_eq!(names, vec!["sample.json".to_string()]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_replaces_the_whole_file_and_a_failed_save_keeps_the_old_one() {
        let dir = temp_dir("replace");
        let path = dir.join("sample.json");
        save_json(&path, &Sample { name: "a much longer first value".into(), count: 1 }).unwrap();
        save_json(&path, &Sample { name: "b".into(), count: 2 }).unwrap();
        // Nothing of the longer first value is left behind the second.
        assert_eq!(read_json::<Sample>(&path), Loaded::Value(Sample { name: "b".into(), count: 2 }));
        // A save that cannot happen (the target is a folder) reports it and changes nothing.
        let blocked = dir.join("folder");
        fs::create_dir_all(&blocked).unwrap();
        let error = write_atomic(&blocked, b"{}").unwrap_err();
        assert!(error.starts_with("Cannot save folder"), "{error}");
        assert!(blocked.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "the temporary file is removed after a failed save");
        assert_eq!(read_json::<Sample>(&path), Loaded::Value(Sample { name: "b".into(), count: 2 }));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_is_not_an_error() {
        let dir = temp_dir("missing");
        assert_eq!(read_json::<Sample>(&dir.join("none.json")), Loaded::Missing);
        assert_eq!(load_json::<Sample>("Sample", &dir.join("none.json")), Sample::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unusable_file_is_moved_aside_and_defaults_are_used() {
        let dir = temp_dir("corrupt");
        for (name, content) in [("cut.json", "{\"name\": \"de"), ("shape.json", "[1, 2, 3]"), ("empty.json", "  \n")] {
            let path = dir.join(name);
            fs::write(&path, content).unwrap();
            let value: Sample = load_json("Sample store", &path);
            assert_eq!(value, Sample::default(), "{name}");
            // The unusable file is kept under another name and the way is free for a save.
            assert!(!path.exists(), "{name}");
            assert_eq!(fs::read_to_string(backup_path(&path)).unwrap(), content, "{name}");
            let notice = notices().into_iter().find(|notice| notice.file == name).expect(name);
            assert_eq!(notice.store, "Sample store");
            assert_eq!(notice.backup.as_deref(), Some(format!("{name}.corrupt").as_str()));
            save_json(&path, &Sample { name: "new".into(), count: 1 }).unwrap();
            assert_eq!(read_json::<Sample>(&path), Loaded::Value(Sample { name: "new".into(), count: 1 }));
        }
        // A second unusable file of the same name replaces the first backup and the notice.
        let path = dir.join("cut.json");
        fs::write(&path, "again").unwrap();
        let _: Sample = load_json("Sample store", &path);
        assert_eq!(fs::read_to_string(backup_path(&path)).unwrap(), "again");
        assert_eq!(notices().iter().filter(|notice| notice.file == "cut.json").count(), 1);
        let _ = fs::remove_dir_all(dir);
    }
}
