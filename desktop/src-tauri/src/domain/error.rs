//! Domain errors — serializable error catalog.
//!
//! `DomainError` is used internally with `?` (thiserror). It converts into `ApiError`
//! at the Tauri command boundary; `ApiError` serializes to `{ "code", "message" }`,
//! which is what the frontend inspects (Tauri IPC has no HTTP status — the `code` carries it).

use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    FolderNotEmpty(String),
    #[error("{0}")]
    MissingInput(String),
    #[error("{0}")]
    Cycle(String),
    #[error("{0}")]
    ReservedContentType(String),
    #[error("{0}")]
    Validation(String),
    /// The storage layer failed (SQLite error, locked or full disk, corruption) —
    /// distinct from bad input so callers and logs can tell the two apart.
    #[error("database error: {0}")]
    Database(String),
}

impl DomainError {
    pub fn code(&self) -> &'static str {
        match self {
            DomainError::NotFound(_) => "not_found",
            DomainError::FolderNotEmpty(_) => "folder_not_empty",
            DomainError::MissingInput(_) => "missing_input",
            DomainError::Cycle(_) => "cycle",
            DomainError::ReservedContentType(_) => "reserved_content_type",
            DomainError::Validation(_) => "validation",
            DomainError::Database(_) => "database",
        }
    }
}

/// Serializable error returned to the frontend via Tauri commands.
#[derive(Debug, Serialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl From<DomainError> for ApiError {
    fn from(e: DomainError) -> Self {
        ApiError {
            code: e.code().to_string(),
            message: e.to_string(),
        }
    }
}

pub type DomainResult<T> = Result<T, DomainError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_failures_have_their_own_code() {
        let e: ApiError = DomainError::Database("disk I/O error".into()).into();
        assert_eq!(e.code, "database");
        assert_eq!(e.message, "database error: disk I/O error");
        let v: ApiError = DomainError::Validation("bad input".into()).into();
        assert_eq!(v.code, "validation");
    }
}
