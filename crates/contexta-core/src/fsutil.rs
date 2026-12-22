use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fd_lock::RwLock;
use rand::Rng;

use crate::error::{CoreError, Result};
use crate::paths::Home;

/// Atomic write: write to <file>.tmp-<random> then rename over target.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let rand_id: u32 = rand::rng().random();
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp_name = format!("{file_name}.tmp-{rand_id:08x}");
    let tmp_path = path.with_file_name(tmp_name);

    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        // On Windows, rename over an existing file usually works with std::fs::rename,
        // but fallback to removing target first only if needed.
        if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp_path, path).map_err(|_| {
                let _ = fs::remove_file(&tmp_path);
                CoreError::Internal(format!("原子写入失败 {}: {e}", path.display()))
            })?;
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::Internal(format!(
                "原子写入失败 {}: {e}",
                path.display()
            )));
        }
    }

    Ok(())
}

/// Write UTF-8 text normalized to LF line endings atomically.
pub fn write_text_atomic(path: &Path, text: &str) -> Result<()> {
    let normalized = text.replace("\r\n", "\n");
    write_atomic(path, normalized.as_bytes())
}

/// Acquire an exclusive cross-process file lock on `~/.contexta/.lock` with a 5s timeout.
pub fn with_lock<T, F>(home: &Home, f: F) -> Result<T>
where
    F: FnOnce() -> Result<T>,
{
    fs::create_dir_all(&home.root)?;
    let lock_path = home.lock_file();
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;

    let mut lock = RwLock::new(file);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match lock.try_write() {
            Ok(_guard) => return f(),
            Err(e) => {
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::PermissionDenied
                    || e.raw_os_error() == Some(33) // Windows ERROR_LOCK_VIOLATION
                {
                    if Instant::now() >= deadline {
                        return Err(CoreError::LockTimeout(
                            "获取 ~/.contexta/.lock 超时（5 秒）".to_string(),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                } else {
                    return Err(CoreError::Internal(format!("文件锁错误: {e}")));
                }
            }
        }
    }
}

/// Normalize a path for storage and comparison:
/// - strip trailing separators (except drive root)
/// - on Windows, strip verbatim `\\?\` prefix and uppercase drive letter.
pub fn normalize_path(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = canonical.to_string_lossy().to_string();

    #[cfg(windows)]
    {
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            if !stripped.starts_with("UNC\\") {
                s = stripped.to_string();
            }
        }
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            let upper = (bytes[0] as char).to_ascii_uppercase();
            s = format!("{upper}{}", &s[1..]);
        }
        while s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
            s.pop();
        }
    }

    #[cfg(not(windows))]
    {
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
    }

    PathBuf::from(s)
}

/// Compare two paths (case-insensitive on Windows).
pub fn paths_equal(a: &Path, b: &Path) -> bool {
    let na = normalize_path(a).to_string_lossy().to_string();
    let nb = normalize_path(b).to_string_lossy().to_string();
    #[cfg(windows)]
    {
        na.replace('/', "\\").eq_ignore_ascii_case(&nb.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        na == nb
    }
}

/// Move a directory, falling back to copy + remove across volumes.
pub fn move_dir(src: &Path, dst: &Path) -> Result<()> {
    if !src.exists() {
        return Err(CoreError::NotFound(format!("源目录不存在: {}", src.display())));
    }
    if dst.exists() {
        return Err(CoreError::TargetExists(format!(
            "目标目录已存在: {}",
            dst.display()
        )));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }

    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }

    // Cross-device fallback: recursive copy then remove source
    copy_dir_all(src, dst)?;
    fs::remove_dir_all(src)?;
    Ok(())
}

pub fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}
