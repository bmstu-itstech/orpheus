//! Plugin registry index parsing and archive installation (PLG-32).
//!
//! A registry is an index (`index.json`) published via git or HTTP that lists available
//! plugins with metadata, URLs and SHA-256 integrity hashes.
//! Installation happens only upon explicit user action and verifies the SHA-256 checksum.

use std::fs;
use std::path::{Path, PathBuf};

use semver::VersionReq;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::archive::{ArchiveLimits, extract_archive};
use crate::error::HostError;

/// One entry in the plugin registry index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: String,
    #[serde(default)]
    pub description: Option<String>,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// The registry index manifest (`index.json`).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct RegistryIndex {
    #[serde(default)]
    pub plugins: Vec<RegistryEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("failed to parse index.json: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("invalid version requirement `{0}`: {1}")]
    VersionReq(String, String),
    #[error("checksum mismatch: expected {expected}, computed {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("archive extraction error: {0}")]
    Extract(#[from] HostError),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

impl RegistryIndex {
    /// Parses an index JSON document.
    pub fn parse(json_str: &str) -> Result<Self, RegistryError> {
        let index: Self = serde_json::from_str(json_str)?;
        Ok(index)
    }

    /// Finds the best matching plugin entry satisfying `version_req`.
    pub fn find(
        &self,
        id: &str,
        version_req: Option<&str>,
    ) -> Result<Option<&RegistryEntry>, RegistryError> {
        let req = match version_req {
            Some(r) => Some(
                VersionReq::parse(r)
                    .map_err(|e| RegistryError::VersionReq(r.to_owned(), e.to_string()))?,
            ),
            None => None,
        };

        let candidate = self.plugins.iter().filter(|p| p.id == id).find(|p| {
            if let Some(r) = &req {
                if let Ok(v) = semver::Version::parse(&p.version) {
                    r.matches(&v)
                } else {
                    false
                }
            } else {
                true
            }
        });

        Ok(candidate)
    }
}

/// Computes SHA-256 hexadecimal string of byte buffer.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Verifies that `bytes` matches `expected_sha256` (case-insensitive).
pub fn verify_checksum(bytes: &[u8], expected_sha256: &str) -> Result<(), RegistryError> {
    let actual = sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(expected_sha256.trim()) {
        return Err(RegistryError::ChecksumMismatch {
            expected: expected_sha256.trim().to_owned(),
            actual,
        });
    }
    Ok(())
}

/// Verifies archive checksum and extracts it into `target_dir` (PLG-32).
pub fn install_archive(
    archive_bytes: &[u8],
    expected_sha256: &str,
    target_dir: &Path,
    limits: &ArchiveLimits,
) -> Result<PathBuf, RegistryError> {
    verify_checksum(archive_bytes, expected_sha256)?;

    fs::create_dir_all(target_dir)?;
    let temp_archive_path = target_dir.join(format!(
        ".tmp-install-{}.sdplugin",
        sha256_hex(archive_bytes)
    ));
    fs::write(&temp_archive_path, archive_bytes)?;

    let extract_result = extract_archive(&temp_archive_path, target_dir, limits);
    let _ = fs::remove_file(&temp_archive_path);

    let extracted_dir = extract_result.map_err(RegistryError::Extract)?;
    Ok(extracted_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_INDEX: &str = r#"{
        "plugins": [
            {
                "id": "org.orpheus.examples.osc-bridge",
                "name": "OSC Bridge",
                "version": "0.1.0",
                "api_version": "1.0",
                "description": "Sends OSC over UDP",
                "url": "https://example.com/osc-bridge-0.1.0.sdplugin",
                "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                "capabilities": ["net.udp"]
            }
        ]
    }"#;

    #[test]
    fn parse_and_find_entry() {
        let index = RegistryIndex::parse(SAMPLE_INDEX).unwrap();
        assert_eq!(index.plugins.len(), 1);

        let p = index
            .find("org.orpheus.examples.osc-bridge", Some("^0.1"))
            .unwrap();
        assert!(p.is_some());
        assert_eq!(p.unwrap().name, "OSC Bridge");

        let p_nomatch = index
            .find("org.orpheus.examples.osc-bridge", Some("^0.2"))
            .unwrap();
        assert!(p_nomatch.is_none());
    }

    #[test]
    fn checksum_verification() {
        let data = b"abc";
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_checksum(data, expected).is_ok());

        let bad = "0000000000000000000000000000000000000000000000000000000000000000";
        assert!(matches!(
            verify_checksum(data, bad),
            Err(RegistryError::ChecksumMismatch { .. })
        ));
    }
}
