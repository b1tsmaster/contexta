use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::index::resolve::ImportTarget;

/// Resolve a raw import/include string to a repo file, repo dir, or external module (§9.6).
pub fn resolve_import_path(
    repo_root: Option<&str>,
    from_rel_path: &str,
    lang: &str,
    raw_import: &str,
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    let cleaned = raw_import.trim().trim_matches(['"', '\'', '<', '>']);
    if cleaned.is_empty() {
        return None;
    }

    match lang {
        "rust" => resolve_rust_import(repo_root, from_rel_path, cleaned, repo_files),
        "ts" | "tsx" | "js" => resolve_ts_import(from_rel_path, cleaned, repo_files),
        "python" => resolve_python_import(from_rel_path, cleaned, repo_files),
        "go" => resolve_go_import(repo_root, cleaned, repo_files),
        "java" => resolve_java_import(cleaned, repo_files),
        "c" | "cpp" => resolve_c_include(from_rel_path, raw_import.trim(), repo_files),
        _ => None,
    }
}

fn resolve_rust_import(
    repo_root: Option<&str>,
    from_rel: &str,
    raw: &str,
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    // Handle `mod foo;` (bare identifier without `::`)
    if !raw.contains("::") && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        let dir = from_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let stem = from_rel
            .rsplit('/')
            .next()
            .unwrap_or(from_rel)
            .strip_suffix(".rs")
            .unwrap_or("");
        let base_dir = if stem == "mod" || stem == "lib" || stem == "main" {
            dir.to_string()
        } else if dir.is_empty() {
            stem.to_string()
        } else {
            format!("{dir}/{stem}")
        };
        for cand in [
            join_rel(&base_dir, &format!("{raw}.rs")),
            join_rel(&base_dir, &format!("{raw}/mod.rs")),
        ] {
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
        return None;
    }

    // Extract base module path (strip `{...}` braces or `::*` or trailing alias)
    let before_brace = raw.split('{').next().unwrap_or(raw).trim_end_matches("::");
    let base = before_brace.split(" as ").next().unwrap_or(before_brace).trim();
    let segs: Vec<&str> = base.split("::").filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return None;
    }

    // Find current crate src prefix
    let src_root = if let Some(idx) = from_rel.find("/src/") {
        format!("{}/src", &from_rel[..idx])
    } else if from_rel.starts_with("src/") {
        "src".to_string()
    } else {
        "".to_string()
    };

    match segs[0] {
        "crate" => {
            if let Some(target) = try_rust_module_in_src(&src_root, &segs[1..], repo_files) {
                return Some(target);
            }
            None
        }
        "self" => {
            let dir = from_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            try_rust_module_in_dir(dir, &segs[1..], repo_files)
        }
        "super" => {
            let mut dir = from_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let stem = from_rel.rsplit('/').next().unwrap_or("");
            if stem != "mod.rs" && stem != "lib.rs" && stem != "main.rs" {
                // `super` from `a/b.rs` means `a/`
            } else {
                dir = dir.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            }
            let mut rest = &segs[1..];
            while rest.first() == Some(&"super") {
                dir = dir.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                rest = &rest[1..];
            }
            try_rust_module_in_dir(dir, rest, repo_files)
        }
        first => {
            // Check workspace crates
            if let Some(root) = repo_root {
                let norm_first = first.replace('-', "_");
                for (crate_name, crate_src) in find_workspace_crates(Path::new(root), repo_files) {
                    if crate_name == norm_first {
                        if let Some(target) =
                            try_rust_module_in_src(&crate_src, &segs[1..], repo_files)
                        {
                            return Some(target);
                        }
                    }
                }
            }
            if matches!(first, "std" | "core" | "alloc") {
                return Some(ImportTarget::External {
                    module_name: first.to_string(),
                });
            }
            Some(ImportTarget::External {
                module_name: first.to_string(),
            })
        }
    }
}

fn try_rust_module_in_src(
    src_root: &str,
    segs: &[&str],
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    if segs.is_empty() {
        for cand in [join_rel(src_root, "lib.rs"), join_rel(src_root, "main.rs")] {
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
        return None;
    }
    // Walk down segments longest-first so `crate::store::Store` resolves to `src/store.rs`
    for len in (1..=segs.len()).rev() {
        let path_part = segs[..len].join("/");
        for cand in [
            join_rel(src_root, &format!("{path_part}.rs")),
            join_rel(src_root, &format!("{path_part}/mod.rs")),
        ] {
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
    }
    None
}

fn try_rust_module_in_dir(
    dir: &str,
    segs: &[&str],
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    for len in (1..=segs.len()).rev() {
        let path_part = segs[..len].join("/");
        for cand in [
            join_rel(dir, &format!("{path_part}.rs")),
            join_rel(dir, &format!("{path_part}/mod.rs")),
        ] {
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
    }
    None
}

fn find_workspace_crates(
    repo_root: &Path,
    repo_files: &HashMap<String, i64>,
) -> Vec<(String, String)> {
    let mut srcs = std::collections::HashSet::new();
    for rel in repo_files.keys() {
        if let Some(idx) = rel.find("/src/") {
            srcs.insert((rel[..idx].to_string(), format!("{}/src", &rel[..idx])));
        } else if rel.starts_with("src/") {
            srcs.insert((String::new(), "src".to_string()));
        }
    }
    let mut out = Vec::new();
    for (dir, src) in srcs {
        let cargo = if dir.is_empty() {
            repo_root.join("Cargo.toml")
        } else {
            repo_root.join(&dir).join("Cargo.toml")
        };
        if let Ok(text) = fs::read_to_string(cargo) {
            let mut in_pkg = false;
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('[') {
                    in_pkg = t == "[package]";
                    continue;
                }
                if in_pkg {
                    if let Some(rest) = t.strip_prefix("name") {
                        if let Some(val) = rest.trim().strip_prefix('=') {
                            let name = val.trim().trim_matches('"').trim_matches('\'');
                            if !name.is_empty() {
                                out.push((name.replace('-', "_"), src.clone()));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn resolve_ts_import(
    from_rel: &str,
    raw: &str,
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    if raw.starts_with("./") || raw.starts_with("../") {
        let from_dir = from_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let resolved = normalize_rel_join(from_dir, raw);
        const EXTS: &[&str] = &[".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs"];
        if let Some(&node_id) = repo_files.get(&resolved) {
            return Some(ImportTarget::File { node_id, conf: 0.95 });
        }
        for ext in EXTS {
            let cand = format!("{resolved}{ext}");
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
        for ext in EXTS {
            let cand = format!("{resolved}/index{ext}");
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
        return None;
    }

    // External npm package: keep `@scope/name` (two segments) or first segment
    let segs: Vec<&str> = raw.split('/').collect();
    let pkg = if raw.starts_with('@') && segs.len() >= 2 {
        format!("{}/{}", segs[0], segs[1])
    } else {
        segs[0].to_string()
    };
    Some(ImportTarget::External { module_name: pkg })
}

fn resolve_python_import(
    from_rel: &str,
    raw: &str,
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    if raw.starts_with('.') {
        let dots = raw.chars().take_while(|&c| c == '.').count();
        let rest = &raw[dots..];
        let mut dir = from_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        for _ in 1..dots {
            dir = dir.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        }
        let sub = rest.replace('.', "/");
        for cand in [
            join_rel(dir, &format!("{sub}.py")),
            join_rel(dir, &format!("{sub}/__init__.py")),
        ] {
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
        return None;
    }

    let sub = raw.replace('.', "/");
    for prefix in ["", "src"] {
        for cand in [
            join_rel(prefix, &format!("{sub}.py")),
            join_rel(prefix, &format!("{sub}/__init__.py")),
        ] {
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
    }
    let first = raw.split('.').next().unwrap_or(raw);
    Some(ImportTarget::External {
        module_name: first.to_string(),
    })
}

fn resolve_go_import(
    repo_root: Option<&str>,
    raw: &str,
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    if let Some(root) = repo_root {
        let gomod = Path::new(root).join("go.mod");
        if let Ok(text) = fs::read_to_string(gomod) {
            if let Some(mod_name) = text.lines().find_map(|l| {
                l.trim()
                    .strip_prefix("module ")
                    .map(|s| s.trim().trim_matches('"').to_string())
            }) {
                if raw == mod_name || raw.starts_with(&format!("{mod_name}/")) {
                    let rel_dir = raw
                        .strip_prefix(&mod_name)
                        .unwrap_or("")
                        .trim_matches('/')
                        .to_string();
                    let prefix = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        format!("{rel_dir}/")
                    };
                    let exists = repo_files
                        .keys()
                        .any(|k| k.starts_with(&prefix) && k.ends_with(".go"));
                    if exists {
                        return Some(ImportTarget::Dir { rel_dir, conf: 0.95 });
                    }
                }
            }
        }
    }
    Some(ImportTarget::External {
        module_name: raw.to_string(),
    })
}

fn resolve_java_import(raw: &str, repo_files: &HashMap<String, i64>) -> Option<ImportTarget> {
    let cleaned = raw
        .strip_prefix("import ")
        .unwrap_or(raw)
        .strip_prefix("static ")
        .unwrap_or(raw)
        .trim_end_matches(';')
        .trim();
    if let Some(pkg) = cleaned.strip_suffix(".*") {
        let dir_part = pkg.replace('.', "/");
        for root in ["src/main/java", "src/test/java", ""] {
            let full = join_rel(root, &dir_part);
            let prefix = format!("{full}/");
            if repo_files.keys().any(|k| k.starts_with(&prefix)) {
                return Some(ImportTarget::Dir {
                    rel_dir: full,
                    conf: 0.95,
                });
            }
        }
    } else {
        let file_part = format!("{}.java", cleaned.replace('.', "/"));
        for root in ["src/main/java", "src/test/java", ""] {
            let cand = join_rel(root, &file_part);
            if let Some(&node_id) = repo_files.get(&cand) {
                return Some(ImportTarget::File { node_id, conf: 0.95 });
            }
        }
    }
    let segs: Vec<&str> = cleaned.split('.').collect();
    let ext = if segs.len() >= 2 {
        format!("{}.{}", segs[0], segs[1])
    } else {
        cleaned.to_string()
    };
    Some(ImportTarget::External { module_name: ext })
}

fn resolve_c_include(
    from_rel: &str,
    raw_with_delims: &str,
    repo_files: &HashMap<String, i64>,
) -> Option<ImportTarget> {
    let is_system = raw_with_delims.starts_with('<');
    let cleaned = raw_with_delims.trim_matches(['"', '<', '>']).replace('\\', "/");
    if is_system {
        return Some(ImportTarget::External {
            module_name: cleaned,
        });
    }
    let from_dir = from_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let direct = normalize_rel_join(from_dir, &cleaned);
    if let Some(&node_id) = repo_files.get(&direct) {
        return Some(ImportTarget::File { node_id, conf: 0.95 });
    }
    // Repo-wide match by filename/suffix
    let suffix = format!("/{cleaned}");
    let mut matches: Vec<(&String, &i64)> = repo_files
        .iter()
        .filter(|(k, _)| k.as_str() == cleaned || k.ends_with(&suffix))
        .collect();
    if matches.len() == 1 {
        return Some(ImportTarget::File {
            node_id: *matches[0].1,
            conf: 0.95,
        });
    }
    if matches.len() > 1 {
        matches.sort_by_key(|(k, _)| common_prefix_len(k, from_rel));
        let best = matches.last()?;
        return Some(ImportTarget::File {
            node_id: *best.1,
            conf: 0.5,
        });
    }
    None
}

fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.trim_start_matches('/').to_string()
    } else {
        format!("{}/{}", dir.trim_end_matches('/'), name.trim_start_matches('/'))
    }
}

fn normalize_rel_join(base_dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(x, y)| x == y)
        .count()
}
