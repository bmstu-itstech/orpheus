//! DAT-01: deterministic JSON.
//!
//! * Known fields are written in **struct declaration order** (that order is part of the
//!   format and only changes together with sd-model).
//! * Unknown fields (`extra`) and free-form objects (`params`, `config`, plugin settings) are
//!   `serde_json::Map`s, which are `BTreeMap`s — i.e. **sorted by key** — as long as the
//!   `preserve_order` feature of serde_json is off (it is; `dat_01_maps_are_sorted` is a
//!   tripwire if somebody enables it).
//! * Two-space indentation, `\n` line endings, trailing newline, UTF-8 without BOM.

use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Result, StorageError};

/// Serializes `value` into the canonical on-disk form.
pub fn to_canonical_bytes<T: Serialize + ?Sized>(value: &T, path: &Path) -> Result<Vec<u8>> {
    let mut out = serde_json::to_vec_pretty(value).map_err(|e| StorageError::json(path, e))?;
    out.push(b'\n');
    Ok(out)
}

/// Parses JSON bytes (an optional UTF-8 BOM is tolerated for hand-edited files).
pub fn from_bytes<T: DeserializeOwned>(bytes: &[u8], path: &Path) -> Result<T> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    serde_json::from_slice(bytes).map_err(|e| StorageError::json(path, e))
}

/// Converts a JSON value into a typed struct, attributing errors to `path`.
pub fn from_value<T: DeserializeOwned>(value: serde_json::Value, path: &Path) -> Result<T> {
    serde_json::from_value(value).map_err(|e| StorageError::json(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dat_01_two_space_indent_and_trailing_newline() {
        let b = to_canonical_bytes(&json!({"a": [1]}), Path::new("x")).unwrap();
        assert_eq!(
            String::from_utf8(b).unwrap(),
            "{\n  \"a\": [\n    1\n  ]\n}\n"
        );
    }

    #[test]
    fn dat_01_maps_are_sorted() {
        let mut m = serde_json::Map::new();
        m.insert("zeta".into(), json!(1));
        m.insert("alpha".into(), json!(2));
        let s = String::from_utf8(to_canonical_bytes(&m, Path::new("x")).unwrap()).unwrap();
        assert!(
            s.find("alpha").unwrap() < s.find("zeta").unwrap(),
            "serde_json preserve_order must stay off"
        );
    }

    #[test]
    fn dat_01_bom_tolerated() {
        let v: serde_json::Value = from_bytes(b"\xEF\xBB\xBF{\"a\":1}", Path::new("x")).unwrap();
        assert_eq!(v["a"], 1);
    }
}
