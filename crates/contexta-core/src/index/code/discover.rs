use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ignore::WalkBuilder;

use crate::index::code::lang::Lang;

pub const MAX_FILE_BYTES: u64 = 1024 * 1024; // 1MB
pub const MAX_REPO_FILES: usize = 50_000;

pub const EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    "third_party",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".nuxt",
    "coverage",
];

#[derive(Debug, Clone)]
pub struct DiscoveredFile {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub lang: Lang,
    pub mtime_ns: i64,
    pub size: i64,
}

pub struct DiscoverResult {
    pub files: Vec<DiscoveredFile>,
    pub truncated: bool,
}

pub fn discover_repo_files(root: &Path) -> DiscoverResult {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(true)
        .follow_links(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .add_custom_ignore_filename(".contextaignore")
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                let name = entry.file_name().to_string_lossy();
                if EXCLUDED_DIRS.contains(&name.as_ref()) {
                    return false;
                }
            }
            true
        });

    let mut files = Vec::new();
    let mut truncated = false;

    for entry in builder.build().flatten() {
        if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
            continue;
        }
        let path = entry.path();
        if is_skipped_filename(path) {
            continue;
        }
        let Some(lang) = Lang::from_path(path) else {
            continue;
        };
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        if rel_path.is_empty() {
            continue;
        }
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);

        files.push(DiscoveredFile {
            abs_path: path.to_path_buf(),
            rel_path,
            lang,
            mtime_ns,
            size: meta.len() as i64,
        });

        if files.len() >= MAX_REPO_FILES {
            truncated = true;
            break;
        }
    }

    DiscoverResult { files, truncated }
}

pub fn is_skipped_filename(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.ends_with(".min.js")
        || name.ends_with(".bundle.js")
        || name.ends_with(".d.ts")
        || name.ends_with("_pb2.py")
        || name.ends_with(".pb.go")
        || name.contains(".generated.")
}

pub fn is_binary_file(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 8192];
    let n = f.read(&mut buf).unwrap_or(0);
    buf[..n].contains(&0)
}

pub fn is_excluded_rel_path(rel_path: &str) -> bool {
    for seg in rel_path.split('/') {
        if seg.starts_with('.') || EXCLUDED_DIRS.contains(&seg) {
            return true;
        }
    }
    false
}
