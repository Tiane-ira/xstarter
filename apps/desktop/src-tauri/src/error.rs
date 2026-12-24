use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("Zip archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("Invalid plugin manifest: {0}")]
    InvalidManifest(String),

    #[error("Permission denied: plugin '{plugin_id}' lacks permission '{permission}'")]
    PermissionDenied {
        plugin_id: String,
        permission: String,
    },

    #[error("Unsupported platform: plugin '{plugin_id}' supports [{supported}] but current OS is '{current}'")]
    UnsupportedPlatform {
        plugin_id: String,
        current: String,
        supported: String,
    },

    #[error("Incompatible host version: plugin '{plugin_id}' requires xstarter >= {required} (current: {current})")]
    HostVersionTooOld {
        plugin_id: String,
        required: String,
        current: String,
    },

    #[error("Integrity check failed: expected SHA-256 {expected}, got {actual}")]
    ChecksumMismatch {
        expected: String,
        actual: String,
    },

    #[error("Network error: {0}")]
    Network(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Shortcut error: {0}")]
    Shortcut(String),

    #[error("Platform operation failed: {0}")]
    Platform(String),

    #[error("Clipboard error: {0}")]
    Clipboard(String),

    #[error("Internal error: {0}")]
    Internal(String),
}

impl serde::Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::ser::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}
