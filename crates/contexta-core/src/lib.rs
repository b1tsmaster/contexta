// ===== 基础设施（配置、路径、原子文件锁、错误） =====
pub mod config;
pub mod error;
pub mod fsutil;
pub mod paths;

// ===== 知识领域（URI、文档、注册表、上下文、待办、知识墙） =====
pub mod context;
pub mod doc;
pub mod inbox;
pub mod registry;
pub mod scan;
pub mod search;
pub mod slug;
pub mod stats;
pub mod store;
pub mod templates;
pub mod uri;
pub mod wall;

// ===== 代码分析与 SQLite 关系索引 =====
pub mod index;

// ===== 通用文件夹 Explore Agent =====
pub mod explore;

// ===== 外部接入（LLM 客户端、共享 MCP 工具） =====
pub mod llm;
pub mod mcp_tools;

pub use config::Config;
pub use doc::{Doc, DocMeta};
pub use error::{CoreError, Result};
pub use paths::Home;
pub use registry::{AddRepoOutcome, CwdContext, ProjectEntry, Registry, RepoEntry};
pub use store::{Scope, Store, WriteInput, WriteResult};
pub use uri::Uri;
