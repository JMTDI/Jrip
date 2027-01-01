//! Small JSON files written atomically.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Reads a JSON file. A damaged file is set aside and treated as missing.
pub fn load_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(path) else {
        return T::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|_| {
        let _ = std::fs::rename(path, sibling(path, ".damaged"));
        T::default()
    })
}

pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(Error::file(parent))?;
    }
    let text = serde_json::to_vec_pretty(value).map_err(|e| Error::other(e.to_string()))?;
    let temp = sibling(path, ".new");
    std::fs::write(&temp, text).map_err(Error::file(&temp))?;
    std::fs::rename(&temp, path).map_err(Error::file(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_files_do_not_stop_loading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/list.json");
        save(&path, &vec![1, 2]).unwrap();
        assert_eq!(load_or_default::<Vec<u8>>(&path), [1, 2]);
        std::fs::write(&path, "{broken").unwrap();
        assert!(load_or_default::<Vec<u8>>(&path).is_empty());
        assert!(sibling(&path, ".damaged").exists());
    }
}
