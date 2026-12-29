pub mod app;
pub mod docs;
pub mod inbox;
pub mod index;
pub mod llm;
pub mod mcp;
pub mod registry;
pub mod wall;

use contexta_core::CoreError;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct CmdError {
    pub code: String,
    pub message: String,
}

impl From<CoreError> for CmdError {
    fn from(e: CoreError) -> Self {
        Self {
            code: e.code().to_string(),
            message: e.message(),
        }
    }
}

impl CmdError {
    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            code: "INTERNAL".to_string(),
            message: msg.into(),
        }
    }
}
