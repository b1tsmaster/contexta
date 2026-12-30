pub mod db;
pub mod docs;
pub mod graph;
pub mod lease;
pub mod query;
pub mod resolve;
pub mod sync;
pub mod tokenize;

#[cfg(feature = "code-index")]
pub mod code;

use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use serde::Serialize;

use crate::error::Result;
use crate::index::db::{open_with_options, IndexDb, SCHEMA_VERSION};
use crate::paths::Home;

const MAX_READER_POOL: usize = 4;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoIndexStatus {
    pub repo_id: String,
    pub code_status: String,
    pub files: i64,
    pub symbols: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_indexed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStatus {
    pub db_path: String,
    pub db_size_bytes: u64,
    pub schema_version: u32,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub repos: Vec<RepoIndexStatus>,
    pub docs: i64,
    pub edges: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexProgress {
    pub repo_id: String,
    pub phase: String, // "discover" | "parse" | "resolve"
    pub done: usize,
    pub total: usize,
}

pub struct IndexHandle {
    home: Home,
    writer: Mutex<IndexDb>,
    readers: Mutex<Vec<Connection>>,
    pub readonly: bool,
    pub needs_full_build: bool,
    pub fts_dirty: bool,
    pub open_message: Option<String>,
    pub owner_kind: &'static str,
}

impl IndexHandle {
    /// Open an IndexHandle. `run_quick_check` should be `true` on desktop app startup,
    /// `false` in standalone MCP processes.
    pub fn open(home: &Home, run_quick_check: bool, owner_kind: &'static str) -> Result<Arc<Self>> {
        let outcome = open_with_options(home, run_quick_check)?;
        Ok(Arc::new(Self {
            home: home.clone(),
            writer: Mutex::new(outcome.db),
            readers: Mutex::new(Vec::new()),
            readonly: outcome.readonly,
            needs_full_build: outcome.needs_full_build,
            fts_dirty: outcome.fts_dirty,
            open_message: outcome.message,
            owner_kind,
        }))
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    pub fn is_readonly(&self) -> bool {
        self.readonly
    }

    pub fn with_writer<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&IndexDb) -> Result<T>,
    {
        let guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn with_reader<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        let conn = {
            let mut pool = self.readers.lock().unwrap_or_else(|e| e.into_inner());
            pool.pop()
        };
        let conn = match conn {
            Some(c) => c,
            None => IndexDb::open_readonly(&self.home)?.conn,
        };
        let res = f(&conn);
        let mut pool = self.readers.lock().unwrap_or_else(|e| e.into_inner());
        if pool.len() < MAX_READER_POOL {
            pool.push(conn);
        }
        res
    }

    pub fn checkpoint_truncate(&self) {
        if !self.readonly {
            let _ = self.with_writer(|db| db.checkpoint_truncate());
        }
    }

    pub fn optimize(&self) {
        if !self.readonly {
            let _ = self.with_writer(|db| db.optimize());
        }
    }

    pub fn reset_schema(&self) -> Result<()> {
        if self.readonly {
            return Err(crate::error::CoreError::Internal("索引数据库为只读模式".to_string()));
        }
        // Clear pooled reader connections before schema drop
        {
            let mut pool = self.readers.lock().unwrap_or_else(|e| e.into_inner());
            pool.clear();
        }
        self.with_writer(|db| db.reset_schema())
    }

    pub fn status(&self) -> Result<IndexStatus> {
        let path = self.home.index_db_path();
        let db_size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let (schema_version, docs, edges, repos) = self.with_reader(|conn| {
            let ver: u32 = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(SCHEMA_VERSION);
            let docs: i64 = conn
                .query_row("SELECT COUNT(*) FROM doc", [], |r| r.get(0))
                .unwrap_or(0);
            let edges: i64 = conn
                .query_row("SELECT COUNT(*) FROM edge", [], |r| r.get(0))
                .unwrap_or(0);
            let mut stmt = conn.prepare(
                "SELECT repo_id, code_status, file_count, symbol_count, code_indexed, error
                 FROM repo_state ORDER BY repo_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(RepoIndexStatus {
                    repo_id: r.get(0)?,
                    code_status: r.get(1)?,
                    files: r.get(2)?,
                    symbols: r.get(3)?,
                    code_indexed: r.get(4)?,
                    error: r.get(5)?,
                })
            })?;
            let repos: Vec<RepoIndexStatus> = rows.filter_map(|r| r.ok()).collect();
            Ok((ver, docs, edges, repos))
        })?;

        Ok(IndexStatus {
            db_path: path.to_string_lossy().to_string(),
            db_size_bytes,
            schema_version,
            available: true,
            message: self.open_message.clone(),
            repos,
            docs,
            edges,
        })
    }

    // Convenience methods matching §11.1 API
    pub fn search_docs(
        &self,
        q: &str,
        scope: &query::SearchScope,
        limit: usize,
    ) -> Result<Vec<crate::search::SearchHit>> {
        query::search_docs(self, q, scope, limit)
    }

    pub fn find_symbols(
        &self,
        q: &str,
        repos: &[String],
        kinds: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<query::SymbolHit>> {
        query::find_symbols(self, q, repos, kinds, limit)
    }

    pub fn neighbors(&self, q: &query::NeighborQuery) -> Result<Vec<query::RelatedNode>> {
        graph::neighbors(self, q)
    }

    pub fn docs_for_code(
        &self,
        target: &query::Target,
        limit: usize,
    ) -> Result<Vec<query::RelatedNode>> {
        graph::docs_for_code(self, target, limit)
    }

    pub fn code_for_doc(&self, uri: &crate::uri::Uri, limit: usize) -> Result<Vec<query::RelatedNode>> {
        graph::code_for_doc(self, uri, limit)
    }

    pub fn callers(
        &self,
        target: &query::Target,
        depth: u8,
        limit: usize,
    ) -> Result<Vec<query::RelatedNode>> {
        graph::callers(self, target, depth, limit)
    }

    pub fn repo_code_overview(
        &self,
        repo_id: &str,
        top_n: usize,
    ) -> Result<graph::RepoCodeOverview> {
        graph::repo_code_overview(self, repo_id, top_n)
    }

    pub fn file_symbols(
        &self,
        repo_id: &str,
        rel_path: &str,
    ) -> Result<Vec<graph::FileSymbolOutline>> {
        graph::file_symbols(self, repo_id, rel_path)
    }
}

pub fn unavailable_status(home: &Home, message: String) -> IndexStatus {
    let path = home.index_db_path();
    let db_size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    IndexStatus {
        db_path: path.to_string_lossy().to_string(),
        db_size_bytes,
        schema_version: SCHEMA_VERSION,
        available: false,
        message: Some(message),
        repos: Vec::new(),
        docs: 0,
        edges: 0,
    }
}

pub fn code_index_enabled() -> bool {
    cfg!(feature = "code-index")
}
