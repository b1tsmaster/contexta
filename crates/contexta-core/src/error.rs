use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("INVALID_ARGUMENT: {0}")]
    InvalidArgument(String),
    #[error("INVALID_URI: {0}")]
    InvalidUri(String),
    #[error("INVALID_PATH: {0}")]
    InvalidPath(String),
    #[error("NOT_FOUND: {0}")]
    NotFound(String),
    #[error("NOT_REGISTERED: {0}")]
    NotRegistered(String),
    #[error("CONFLICT: {0}")]
    Conflict(String),
    #[error("REPO_ID_CONFLICT: {0}")]
    RepoIdConflict(String),
    #[error("TARGET_EXISTS: {0}")]
    TargetExists(String),
    #[error("FORBIDDEN: {0}")]
    Forbidden(String),
    #[error("LOCK_TIMEOUT: {0}")]
    LockTimeout(String),
    #[error("INTERNAL: {0}")]
    Internal(String),
}

impl CoreError {
    pub fn code(&self) -> &'static str {
        match self {
            CoreError::InvalidArgument(_) => "INVALID_ARGUMENT",
            CoreError::InvalidUri(_) => "INVALID_URI",
            CoreError::InvalidPath(_) => "INVALID_PATH",
            CoreError::NotFound(_) => "NOT_FOUND",
            CoreError::NotRegistered(_) => "NOT_REGISTERED",
            CoreError::Conflict(_) => "CONFLICT",
            CoreError::RepoIdConflict(_) => "REPO_ID_CONFLICT",
            CoreError::TargetExists(_) => "TARGET_EXISTS",
            CoreError::Forbidden(_) => "FORBIDDEN",
            CoreError::LockTimeout(_) => "LOCK_TIMEOUT",
            CoreError::Internal(_) => "INTERNAL",
        }
    }

    pub fn message(&self) -> String {
        let s = self.to_string();
        let prefix = format!("{}: ", self.code());
        s.strip_prefix(&prefix).unwrap_or(&s).to_string()
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::Internal(e.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::Internal(e.to_string())
    }
}

impl From<serde_yml::Error> for CoreError {
    fn from(e: serde_yml::Error) -> Self {
        CoreError::Internal(e.to_string())
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Internal(format!("SQLite 错误: {e}"))
    }
}
