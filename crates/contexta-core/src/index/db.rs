use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Local;
use rusqlite::{params, Connection, OpenFlags};

use crate::doc::now_rfc3339;
use crate::error::{CoreError, Result};
use crate::paths::Home;

pub const SCHEMA_VERSION: u32 = 1;
pub const TOKENIZER_VERSION: u32 = 1;

const SCHEMA_SQL: &str = include_str!("schema.sql");

pub struct IndexDb {
    pub(crate) conn: Connection,
    pub path: PathBuf,
    pub readonly: bool,
}

pub struct OpenOutcome {
    pub db: IndexDb,
    pub needs_full_build: bool,
    pub fts_dirty: bool,
    pub readonly: bool,
    pub message: Option<String>,
}

fn apply_pragmas(conn: &Connection, readonly: bool) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    if !readonly {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -16000;
             PRAGMA mmap_size = 268435456;",
        )?;
    } else {
        conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -16000;",
        )?;
    }
    Ok(())
}

impl IndexDb {
    /// Open (or create/rebuild) the index database for read-write access.
    /// `run_quick_check` should be `true` for the desktop app startup and `false` for MCP processes.
    pub fn open(home: &Home) -> Result<IndexDb> {
        Ok(open_with_options(home, false)?.db)
    }

    pub fn open_readonly(home: &Home) -> Result<IndexDb> {
        let path = home.index_db_path();
        if !path.exists() {
            return Err(CoreError::NotFound("index.db 不存在".to_string()));
        }
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        apply_pragmas(&conn, true)?;
        Ok(IndexDb {
            conn,
            path,
            readonly: true,
        })
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = stmt.query(params![key])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row.get(0)?))
        } else {
            Ok(None)
        }
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        if self.readonly {
            return Err(CoreError::Internal("索引数据库为只读模式".to_string()));
        }
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn checkpoint_truncate(&self) -> Result<()> {
        if !self.readonly {
            let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        Ok(())
    }

    pub fn optimize(&self) -> Result<()> {
        if !self.readonly {
            let _ = self.conn.execute_batch("PRAGMA optimize;");
        }
        Ok(())
    }

    /// Drop all tables and recreate a fresh empty schema inside an EXCLUSIVE transaction.
    /// Multi-process safe on Windows (never unlinks the live db file).
    pub fn reset_schema(&self) -> Result<()> {
        if self.readonly {
            return Err(CoreError::Internal("索引数据库为只读模式".to_string()));
        }
        self.conn.execute_batch("BEGIN EXCLUSIVE")?;
        let res = (|| -> Result<()> {
            drop_all_tables(&self.conn)?;
            init_schema_in_tx(&self.conn)?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn execute_immediate<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        if self.readonly {
            return Err(CoreError::Internal("索引数据库为只读模式".to_string()));
        }
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(&self.conn) {
            Ok(v) => {
                if let Err(e) = self.conn.execute_batch("COMMIT") {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    return Err(e.into());
                }
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}

pub fn open_with_options(home: &Home, run_quick_check: bool) -> Result<OpenOutcome> {
    fs::create_dir_all(&home.root)?;
    let path = home.index_db_path();
    let corrupt_marker = home.index_corrupt_marker();
    let force_corrupt = run_quick_check && corrupt_marker.exists();

    if force_corrupt {
        let _ = fs::remove_file(&corrupt_marker);
        rename_corrupt_db(&path);
    }

    let existed = path.exists();
    if !existed {
        let conn = Connection::open(&path)?;
        apply_pragmas(&conn, false)?;
        init_schema(&conn)?;
        return Ok(OpenOutcome {
            db: IndexDb {
                conn,
                path,
                readonly: false,
            },
            needs_full_build: true,
            fts_dirty: false,
            readonly: false,
            message: None,
        });
    }

    let conn = match Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            if run_quick_check {
                tracing::warn!("index.db open failed, rebuilding: {e}");
                rename_corrupt_db(&path);
                let conn = Connection::open(&path)?;
                apply_pragmas(&conn, false)?;
                init_schema(&conn)?;
                return Ok(OpenOutcome {
                    db: IndexDb {
                        conn,
                        path,
                        readonly: false,
                    },
                    needs_full_build: true,
                    fts_dirty: false,
                    readonly: false,
                    message: Some("索引损坏，已重新创建".to_string()),
                });
            }
            return Err(e.into());
        }
    };

    if let Err(e) = apply_pragmas(&conn, false) {
        if run_quick_check && is_corrupt_err(&e) {
            drop(conn);
            rename_corrupt_db(&path);
            let conn = Connection::open(&path)?;
            apply_pragmas(&conn, false)?;
            init_schema(&conn)?;
            return Ok(OpenOutcome {
                db: IndexDb {
                    conn,
                    path,
                    readonly: false,
                },
                needs_full_build: true,
                fts_dirty: false,
                readonly: false,
                message: Some("索引损坏，已重新创建".to_string()),
            });
        }
        return Err(e.into());
    }

    if run_quick_check {
        let check = conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0));
        match check {
            Ok(ref s) if s == "ok" => {}
            other => {
                tracing::warn!("index.db quick_check failed: {other:?}");
                drop(conn);
                rename_corrupt_db(&path);
                let conn = Connection::open(&path)?;
                apply_pragmas(&conn, false)?;
                init_schema(&conn)?;
                return Ok(OpenOutcome {
                    db: IndexDb {
                        conn,
                        path,
                        readonly: false,
                    },
                    needs_full_build: true,
                    fts_dirty: false,
                    readonly: false,
                    message: Some("索引损坏，已归档并重新创建".to_string()),
                });
            }
        }
    }

    let db_ver = read_schema_version(&conn);
    match db_ver {
        None => {
            // Empty or uninitialized db -> create schema
            conn.execute_batch("BEGIN EXCLUSIVE")?;
            let res = (|| -> Result<()> {
                drop_all_tables(&conn)?;
                init_schema_in_tx(&conn)?;
                Ok(())
            })();
            match res {
                Ok(()) => conn.execute_batch("COMMIT")?,
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK");
                    return Err(e);
                }
            }
            Ok(OpenOutcome {
                db: IndexDb {
                    conn,
                    path,
                    readonly: false,
                },
                needs_full_build: true,
                fts_dirty: false,
                readonly: false,
                message: None,
            })
        }
        Some(v) if v < SCHEMA_VERSION => {
            conn.execute_batch("BEGIN EXCLUSIVE")?;
            let recheck = read_schema_version(&conn);
            if recheck == Some(SCHEMA_VERSION) {
                conn.execute_batch("COMMIT")?;
                return check_tokenizer_version(conn, path);
            }
            let res = (|| -> Result<()> {
                drop_all_tables(&conn)?;
                init_schema_in_tx(&conn)?;
                Ok(())
            })();
            match res {
                Ok(()) => conn.execute_batch("COMMIT")?,
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK");
                    return Err(e);
                }
            }
            Ok(OpenOutcome {
                db: IndexDb {
                    conn,
                    path,
                    readonly: false,
                },
                needs_full_build: true,
                fts_dirty: false,
                readonly: false,
                message: Some(format!("索引 schema 从 v{v} 升级至 v{SCHEMA_VERSION}，已重建")),
            })
        }
        Some(v) if v > SCHEMA_VERSION => {
            let msg = format!(
                "索引由更新版本创建（db=v{v}, code=v{SCHEMA_VERSION}），已切换为只读降级模式"
            );
            tracing::warn!("{msg}");
            drop(conn);
            let ro = IndexDb::open_readonly(home)?;
            Ok(OpenOutcome {
                db: ro,
                needs_full_build: false,
                fts_dirty: false,
                readonly: true,
                message: Some(msg),
            })
        }
        Some(_) => check_tokenizer_version(conn, path),
    }
}

fn check_tokenizer_version(conn: Connection, path: PathBuf) -> Result<OpenOutcome> {
    let tok_ver: Option<u32> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'tokenizer_version'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.parse().ok());
    let fts_dirty = tok_ver != Some(TOKENIZER_VERSION);
    Ok(OpenOutcome {
        db: IndexDb {
            conn,
            path,
            readonly: false,
        },
        needs_full_build: false,
        fts_dirty,
        readonly: false,
        message: None,
    })
}

fn read_schema_version(conn: &Connection) -> Option<u32> {
    let has_meta: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='meta'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if has_meta == 0 {
        return None;
    }
    conn.query_row(
        "SELECT value FROM meta WHERE key = 'schema_version'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| s.parse::<u32>().ok())
}

fn drop_all_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let tables: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.filter_map(|r| r.ok()).collect()
    };
    for t in tables {
        // FTS5 shadow tables are automatically dropped with their virtual table.
        if t.contains("_fts_") {
            continue;
        }
        let escaped = t.replace('"', "\"\"");
        let _ = conn.execute_batch(&format!("DROP TABLE IF EXISTS \"{escaped}\";"));
    }
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(())
}

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch("BEGIN EXCLUSIVE")?;
    let res = init_schema_in_tx(conn);
    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn init_schema_in_tx(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA_SQL)?;
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    let now = now_rfc3339();
    for (k, v) in [
        ("schema_version", SCHEMA_VERSION.to_string()),
        ("tokenizer_version", TOKENIZER_VERSION.to_string()),
        ("dict_hash", "0".to_string()),
        ("created", now),
    ] {
        conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)",
            params![k, v],
        )?;
    }
    Ok(())
}

pub fn rename_corrupt_db(path: &Path) {
    if !path.exists() {
        return;
    }
    let ts = Local::now().format("%Y%m%d-%H%M%S");
    let backup = path.with_file_name(format!("index.db.corrupt-{ts}"));
    let _ = fs::rename(path, &backup);
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{}", path.display(), suffix));
        if side.exists() {
            let _ = fs::remove_file(side);
        }
    }
}

pub fn is_corrupt_err(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(
                f.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            )
    )
}

pub fn is_busy_err(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(
                f.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

pub fn mark_corrupt_for_app(home: &Home) {
    let marker = home.index_corrupt_marker();
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&marker, now_rfc3339());
}
