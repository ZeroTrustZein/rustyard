//! JSON files that commands hand to each other.

use std::path::Path;

pub(super) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Vec<String>> {
    let text = std::fs::read_to_string(path).map_err(|e| vec![format!("{}: {e}", path.display())])?;
    serde_json::from_str(&text).map_err(|e| vec![format!("{}: {e}", path.display())])
}

pub(super) fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), Vec<String>> {
    let text = serde_json::to_string_pretty(value).map_err(|e| vec![e.to_string()])?;
    std::fs::write(path, text).map_err(|e| vec![format!("{}: {e}", path.display())])
}
