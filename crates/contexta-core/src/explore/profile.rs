use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

use crate::error::Result;
use crate::scan::{scan_repo, RepoFacts};

const MAX_PROFILE_FILES: usize = 20_000;
const MAX_TREE_LINES: usize = 160;
const MAX_NOTABLE_FILES: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    Code,
    Docs,
    #[serde(rename = "creative_3d")]
    Creative3D,
    Media,
    Mixed,
    Unknown,
}

impl FolderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FolderKind::Code => "code",
            FolderKind::Docs => "docs",
            FolderKind::Creative3D => "creative_3d",
            FolderKind::Media => "media",
            FolderKind::Mixed => "mixed",
            FolderKind::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BucketStat {
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CategoryStats {
    pub code: BucketStat,
    pub docs: BucketStat,
    pub creative_3d: BucketStat,
    pub media: BucketStat,
    pub other: BucketStat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotableFile {
    pub path: String,
    pub category: String,
    pub size: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderProfile {
    pub name: String,
    pub root: String,
    pub is_git: bool,
    pub primary_kind: FolderKind,
    pub tags: Vec<String>,
    pub total_files: u64,
    pub truncated: bool,
    pub stats: CategoryStats,
    pub top_tree: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_facts: Option<RepoFacts>,
    pub notable_files: Vec<NotableFile>,
    pub profile_hash: String,
}

impl FolderProfile {
    pub fn has_code(&self) -> bool {
        self.stats.code.files > 0 || self.tags.iter().any(|t| t.starts_with("code:"))
    }

    pub fn has_docs(&self) -> bool {
        self.stats.docs.files > 0 || self.tags.iter().any(|t| t.starts_with("docs:"))
    }

    pub fn has_3d(&self) -> bool {
        self.stats.creative_3d.files > 0 || self.tags.iter().any(|t| t.starts_with("3d:"))
    }

    pub fn has_media(&self) -> bool {
        self.stats.media.files > 0 || self.tags.iter().any(|t| t.starts_with("media:"))
    }

    /// Compact summary block fed to the Explore Agent prompt.
    pub fn to_prompt_summary(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!(
            "文件夹名称: {}\n主类型: {}\n标签: {}\nGit 仓库: {}\n扫描文件数: {}{}\n",
            self.name,
            self.primary_kind.as_str(),
            if self.tags.is_empty() {
                "无".to_string()
            } else {
                self.tags.join(", ")
            },
            if self.is_git { "是" } else { "否" },
            self.total_files,
            if self.truncated { "（已达上限截断）" } else { "" }
        ));
        s.push_str(&format!(
            "分类统计: 代码 {} 个 / 文档 {} 个 / 3D资产 {} 个 / 音视频图片 {} 个 / 其他 {} 个\n",
            self.stats.code.files,
            self.stats.docs.files,
            self.stats.creative_3d.files,
            self.stats.media.files,
            self.stats.other.files,
        ));
        if let Some(ref cf) = self.code_facts {
            if !cf.languages.is_empty() {
                let langs = cf
                    .languages
                    .iter()
                    .map(|(l, n)| format!("{l}({n})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                s.push_str(&format!("主要编程语言: {langs}\n"));
            }
            if !cf.manifests.is_empty() {
                let ms = cf
                    .manifests
                    .iter()
                    .map(|m| m.file.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                s.push_str(&format!("工程清单: {ms}\n"));
            }
        }
        if !self.notable_files.is_empty() {
            s.push_str("高价值文件:\n");
            for f in self.notable_files.iter().take(18) {
                s.push_str(&format!(
                    "- {} [{}] ({}, {} bytes)\n",
                    f.path, f.category, f.reason, f.size
                ));
            }
        }
        if !self.top_tree.is_empty() {
            s.push_str("顶层目录树:\n```text\n");
            for line in self.top_tree.iter().take(80) {
                s.push_str(line);
                s.push('\n');
            }
            s.push_str("```\n");
        }
        s
    }
}

pub fn should_skip_dir_name(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "node_modules"
            | "target"
            | "build"
            | "dist"
            | ".contexta"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".next"
            | ".turbo"
            | "Library"
            | "Temp"
            | "Obj"
    )
}

pub fn profile_folder(root: &Path) -> Result<FolderProfile> {
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("folder")
        .to_string();
    let is_git = root.join(".git").exists();

    let mut stats = CategoryStats::default();
    let mut tag_counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut top_tree = Vec::new();
    let mut total_files = 0u64;
    let mut truncated = false;
    let mut hash_input = String::new();

    // Candidate buckets for notable files
    let mut notables: Vec<(u8, u64, NotableFile)> = Vec::new();
    let mut non_readme_docs = 0u64;
    let mut non_trivial_images = 0u64;

    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let n = e.file_name().to_string_lossy();
                return !should_skip_dir_name(&n);
            }
            true
        })
        .build();

    for entry in walker.flatten() {
        let depth = entry.depth();
        if depth == 0 {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);

        if depth <= 3 && top_tree.len() < MAX_TREE_LINES {
            let suffix = if is_dir { "/" } else { "" };
            let indent = "  ".repeat(depth.saturating_sub(1));
            let fname = entry.file_name().to_string_lossy();
            top_tree.push(format!("{indent}{fname}{suffix}"));
        }

        if is_dir {
            continue;
        }

        if total_files >= MAX_PROFILE_FILES as u64 {
            truncated = true;
            break;
        }
        total_files += 1;

        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let fname = entry.file_name().to_string_lossy().to_string();
        let fname_lower = fname.to_ascii_lowercase();
        let ext = entry
            .path()
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        // Exclude backup `.blend1`/`.blend2` from skewing stats or notable list
        if ext == "blend1" || ext == "blend2" {
            stats.other.files += 1;
            stats.other.bytes += size;
            continue;
        }

        if hash_input.len() < 64_000 {
            hash_input.push_str(&format!("{rel_str}:{size}\n"));
        }

        let (cat, tag) = classify_file(&fname_lower, &ext);
        match cat {
            "code" => {
                stats.code.files += 1;
                stats.code.bytes += size;
            }
            "docs" => {
                stats.docs.files += 1;
                stats.docs.bytes += size;
                if !is_repo_doc_boilerplate(&fname_lower) {
                    non_readme_docs += 1;
                }
            }
            "creative_3d" => {
                stats.creative_3d.files += 1;
                stats.creative_3d.bytes += size;
            }
            "media" => {
                stats.media.files += 1;
                stats.media.bytes += size;
                if !is_icon_or_tiny_image(&rel_str, &fname_lower, size) {
                    non_trivial_images += 1;
                }
            }
            _ => {
                stats.other.files += 1;
                stats.other.bytes += size;
            }
        }
        if let Some(t) = tag {
            *tag_counts.entry(t.to_string()).or_insert(0) += 1;
        }

        // Score notable files (lower priority number = higher importance)
        if let Some((prio, reason)) = notable_reason(&fname_lower, &ext, depth, size) {
            notables.push((
                prio,
                size,
                NotableFile {
                    path: rel_str,
                    category: cat.to_string(),
                    size,
                    reason: reason.to_string(),
                },
            ));
        }
    }

    // Sort tags by count descending
    let mut tags_vec: Vec<(String, u64)> = tag_counts.into_iter().collect();
    tags_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let tags: Vec<String> = tags_vec.into_iter().map(|(k, _)| k).take(12).collect();

    // Sort notable files: priority asc, size desc, path asc
    notables.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.path.cmp(&b.2.path))
    });
    let mut seen_paths = HashSet::new();
    let notable_files: Vec<NotableFile> = notables
        .into_iter()
        .map(|(_, _, n)| n)
        .filter(|n| seen_paths.insert(n.path.clone()))
        .take(MAX_NOTABLE_FILES)
        .collect();

    let primary_kind = determine_primary_kind(&stats, non_readme_docs, non_trivial_images, is_git);

    let code_facts = if is_git || stats.code.files > 0 {
        scan_repo(root).ok()
    } else {
        None
    };

    let hash_seed = format!(
        "{}|{}|{}|{hash_input}",
        primary_kind.as_str(),
        tags.join(","),
        total_files
    );
    let profile_hash = format!("{:016x}", xxh3_64(hash_seed.as_bytes()));

    Ok(FolderProfile {
        name,
        root: root.to_string_lossy().to_string(),
        is_git,
        primary_kind,
        tags,
        total_files,
        truncated,
        stats,
        top_tree,
        code_facts,
        notable_files,
        profile_hash,
    })
}

fn classify_file(fname_lower: &str, ext: &str) -> (&'static str, Option<&'static str>) {
    if fname_lower == "cmakelists.txt" || fname_lower == "makefile" || fname_lower == "dockerfile" {
        return ("code", Some("code:build"));
    }
    match ext {
        "rs" => ("code", Some("code:rust")),
        "c" | "h" => ("code", Some("code:c")),
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" | "inl" => ("code", Some("code:cpp")),
        "ts" | "tsx" => ("code", Some("code:typescript")),
        "js" | "jsx" | "mjs" | "cjs" => ("code", Some("code:javascript")),
        "py" | "pyi" => ("code", Some("code:python")),
        "go" => ("code", Some("code:go")),
        "java" => ("code", Some("code:java")),
        "kt" | "kts" => ("code", Some("code:kotlin")),
        "cs" => ("code", Some("code:csharp")),
        "rb" => ("code", Some("code:ruby")),
        "php" => ("code", Some("code:php")),
        "swift" => ("code", Some("code:swift")),
        "dart" => ("code", Some("code:dart")),
        "vue" | "svelte" => ("code", Some("code:web")),
        "lua" => ("code", Some("code:lua")),
        "sql" => ("code", Some("code:sql")),
        "sh" | "ps1" | "bat" | "cmd" => ("code", Some("code:shell")),
        "glsl" | "hlsl" | "wgsl" | "frag" | "vert" => ("code", Some("code:shader")),
        "cmake" => ("code", Some("code:build")),

        "md" | "markdown" | "mdx" => ("docs", Some("docs:markdown")),
        "pdf" => ("docs", Some("docs:pdf")),
        "docx" | "doc" => ("docs", Some("docs:docx")),
        "pptx" | "ppt" => ("docs", Some("docs:pptx")),
        "xlsx" | "xls" | "csv" => ("docs", Some("docs:spreadsheet")),
        "epub" => ("docs", Some("docs:epub")),
        "txt" | "rst" | "adoc" | "org" | "rtf" => ("docs", Some("docs:text")),

        "blend" => ("creative_3d", Some("3d:blender")),
        "gltf" | "glb" => ("creative_3d", Some("3d:gltf")),
        "fbx" => ("creative_3d", Some("3d:fbx")),
        "obj" | "mtl" => ("creative_3d", Some("3d:obj")),
        "usd" | "usda" | "usdc" | "usdz" => ("creative_3d", Some("3d:usd")),
        "stl" | "dae" | "3ds" | "ply" => ("creative_3d", Some("3d:mesh")),
        "max" | "ma" | "mb" | "hip" | "c4d" | "spp" | "zpr" | "ztl" => {
            ("creative_3d", Some("3d:dcc"))
        }
        "unity" | "prefab" | "uasset" | "umap" => ("creative_3d", Some("3d:engine")),

        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tga" | "tif" | "tiff" | "exr"
        | "hdr" | "psd" | "svg" => ("media", Some("media:image")),
        "mp4" | "mov" | "mkv" | "avi" | "webm" => ("media", Some("media:video")),
        "mp3" | "wav" | "flac" | "ogg" | "aac" | "m4a" => ("media", Some("media:audio")),
        _ => ("other", None),
    }
}

fn is_repo_doc_boilerplate(fname_lower: &str) -> bool {
    matches!(
        fname_lower,
        "readme.md"
            | "readme.txt"
            | "changelog.md"
            | "contributing.md"
            | "license"
            | "license.md"
            | "license.txt"
            | "code_of_conduct.md"
            | "security.md"
            | "agents.md"
            | "claude.md"
    )
}

fn is_icon_or_tiny_image(rel_str: &str, fname_lower: &str, size: u64) -> bool {
    if size < 15_000 {
        return true;
    }
    let rl = rel_str.to_ascii_lowercase();
    rl.contains("/icons/") || fname_lower.contains("favicon") || fname_lower.starts_with("icon")
}

fn notable_reason(fname_lower: &str, ext: &str, depth: usize, size: u64) -> Option<(u8, &'static str)> {
    if fname_lower.starts_with("readme") && depth <= 2 {
        return Some((0, "README"));
    }
    if matches!(
        fname_lower,
        "cargo.toml"
            | "package.json"
            | "cmakelists.txt"
            | "pyproject.toml"
            | "go.mod"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
    ) && depth <= 2
    {
        return Some((1, "工程清单"));
    }
    match ext {
        "blend" => Some((if depth <= 2 { 1 } else { 2 }, "Blender 工程")),
        "gltf" | "glb" => Some((2, "glTF/GLB 模型")),
        "fbx" | "usd" | "usda" | "usdc" | "usdz" => Some((2, "3D 资产")),
        "pdf" => Some((if depth <= 2 { 1 } else { 2 }, "PDF 文档")),
        "docx" | "pptx" | "xlsx" | "epub" => Some((2, "办公/电子文档")),
        "md" | "markdown" if depth <= 2 && !is_repo_doc_boilerplate(fname_lower) => {
            Some((3, "Markdown 文档"))
        }
        "png" | "jpg" | "jpeg" | "webp" if size >= 40_000 && depth <= 3 => {
            Some((4, "代表性图片"))
        }
        "c" | "cpp" | "rs" | "go" | "py" | "ts" | "js" | "java"
            if matches!(
                fname_lower,
                "main.rs" | "lib.rs" | "main.cpp" | "main.c" | "main.py" | "main.go" | "index.ts" | "app.tsx" | "main.ts"
            ) && depth <= 3 =>
        {
            Some((2, "代码入口"))
        }
        _ => None,
    }
}

fn determine_primary_kind(
    stats: &CategoryStats,
    non_readme_docs: u64,
    non_trivial_images: u64,
    is_git: bool,
) -> FolderKind {
    let has_code = stats.code.files > 0;
    let has_3d = stats.creative_3d.files > 0;
    let has_docs = non_readme_docs > 0;
    let has_media = non_trivial_images >= 3
        || (stats.media.files > 0 && !has_code && !has_3d && !has_docs);

    // Count major modalities
    let code_major = stats.code.files >= 3 || (is_git && has_code);
    let doc_major = non_readme_docs >= 3 || (!code_major && non_readme_docs > 0);
    let three_d_major = has_3d;
    let media_major = (!code_major && non_trivial_images >= 3)
        || (stats.media.files >= 10 && stats.media.files > stats.code.files);

    let majors = [code_major, doc_major, three_d_major, media_major]
        .into_iter()
        .filter(|b| *b)
        .count();

    if majors >= 2 {
        // Pure code repos often carry a handful of docs; only treat as Mixed if docs are a significant share
        if code_major && doc_major && !three_d_major && !media_major {
            if is_git && stats.code.files >= non_readme_docs * 3 {
                return FolderKind::Code;
            }
        }
        return FolderKind::Mixed;
    }

    if three_d_major {
        return FolderKind::Creative3D;
    }
    if code_major || (is_git && has_code) {
        return FolderKind::Code;
    }
    if has_docs || stats.docs.files > 0 {
        return FolderKind::Docs;
    }
    if has_media || stats.media.files > 0 {
        return FolderKind::Media;
    }
    if is_git {
        FolderKind::Code
    } else {
        FolderKind::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn profiles_code_docs_3d_and_mixed_folders() {
        let tmp = TempDir::new().unwrap();

        // 1. C++ repo
        let cpp = tmp.path().join("cpp-proj");
        fs::create_dir_all(cpp.join(".git")).unwrap();
        fs::create_dir_all(cpp.join("src")).unwrap();
        fs::write(cpp.join("CMakeLists.txt"), "project(demo)").unwrap();
        fs::write(cpp.join("README.md"), "# Demo").unwrap();
        fs::write(cpp.join("src/main.cpp"), "int main() { return 0; }").unwrap();
        fs::write(cpp.join("src/engine.cpp"), "void run() {}").unwrap();
        fs::write(cpp.join("src/engine.h"), "void run();").unwrap();
        let p = profile_folder(&cpp).unwrap();
        assert_eq!(p.primary_kind, FolderKind::Code);
        assert!(p.is_git);
        assert!(p.has_code());
        assert!(p.tags.iter().any(|t| t == "code:cpp"));

        // 2. Docs folder
        let docs = tmp.path().join("research-docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("plan.md"), "# Plan").unwrap();
        fs::write(docs.join("spec.pdf"), b"%PDF-1.4").unwrap();
        fs::write(docs.join("notes.docx"), b"PK\x03\x04").unwrap();
        let p = profile_folder(&docs).unwrap();
        assert_eq!(p.primary_kind, FolderKind::Docs);
        assert!(!p.is_git);
        assert!(p.has_docs());
        assert!(p.tags.iter().any(|t| t == "docs:pdf"));
        assert!(p.tags.iter().any(|t| t == "docs:docx"));

        // 3. Blender 3D folder
        let b3d = tmp.path().join("blender-scene");
        fs::create_dir_all(&b3d).unwrap();
        fs::write(b3d.join("hero.blend"), b"BLENDER-v306").unwrap();
        fs::write(b3d.join("albedo.png"), vec![0u8; 50_000]).unwrap();
        let p = profile_folder(&b3d).unwrap();
        assert_eq!(p.primary_kind, FolderKind::Creative3D);
        assert!(p.has_3d());
        assert!(p.tags.iter().any(|t| t == "3d:blender"));

        // 4. Mixed folder
        let mixed = tmp.path().join("game-slice");
        fs::create_dir_all(mixed.join("code")).unwrap();
        fs::create_dir_all(mixed.join("art")).unwrap();
        fs::create_dir_all(mixed.join("design")).unwrap();
        for i in 0..4 {
            fs::write(mixed.join(format!("code/m{i}.cpp")), "int x;").unwrap();
        }
        fs::write(mixed.join("art/level.blend"), b"BLENDER-v400").unwrap();
        fs::write(mixed.join("design/gdd.pdf"), b"%PDF-1.7").unwrap();
        fs::write(mixed.join("design/story.md"), "# Story").unwrap();
        fs::write(mixed.join("design/items.docx"), b"PK\x03\x04").unwrap();
        let p = profile_folder(&mixed).unwrap();
        assert_eq!(p.primary_kind, FolderKind::Mixed);
        assert!(p.has_code() && p.has_3d() && p.has_docs());
    }
}
