//! Typed command errors with a human hint (ARC-15, UI-12: "what happened → what to do").

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    InvalidArgument,
    Conflict,
    /// Blocked by Show mode (SAFE-01).
    ForbiddenInShow,
    /// Project opened read-only (DAT-04: newer schema).
    ReadOnly,
    /// Playlist is locked (AUD-16).
    Locked,
    Unsupported,
    NothingToUndo,
    NothingToRedo,
    /// Plugin lacks a capability (§15.4).
    PermissionDenied,
    Unavailable,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, thiserror::Error)]
#[error("{message}")]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
    /// What the operator can do about it.
    pub hint: String,
}

impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.into(),
        }
    }
    pub fn not_found(what: &str, key: &str) -> Self {
        Self::new(
            ErrorCode::NotFound,
            format!("{what} `{key}` not found"),
            "Check the name or id; the object may have been removed.",
        )
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::InvalidArgument,
            message,
            "Fix the command arguments and retry.",
        )
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::Conflict,
            message,
            "Use a different id or remove the existing object.",
        )
    }
    pub fn forbidden_in_show(kind: &str) -> Self {
        Self::new(
            ErrorCode::ForbiddenInShow,
            format!("`{kind}` changes the project and is blocked in Show mode"),
            "Switch to Edit mode to change the project.",
        )
    }
    pub fn locked(what: &str) -> Self {
        Self::new(
            ErrorCode::Locked,
            format!("{what} is locked"),
            "Unlock it in the inspector before editing.",
        )
    }
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::Unavailable,
            message,
            "The subsystem is not running; check Diagnostics.",
        )
    }
}
