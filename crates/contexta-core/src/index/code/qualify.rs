use std::fs;
use std::path::Path;

use crate::index::code::lang::Lang;

/// Compute the module prefix (and `file.package` value) for a source file (§9.5).
pub fn compute_package(lang: Lang, rel_path: &str, source: &str) -> Option<String> {
    match lang {
        Lang::Rust => Some(rust_module_path(rel_path)),
        Lang::Python => Some(python_module_path(rel_path)),
        Lang::Go => {
            let dir = rel_path.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
            Some(dir.to_string())
        }
        Lang::Java => extract_java_package(source).or_else(|| {
            rel_path.rsplit_once('/').map(|(d, _)| d.replace('/', "."))
        }),
        Lang::Ts | Lang::Tsx | Lang::Js => {
            Some(strip_extension(rel_path).to_string())
        }
        Lang::C | Lang::Cpp => None,
    }
}

/// Build the full `symbol.qualname` and the module-stripped node key suffix (`#<scope>`).
pub fn build_qualname(
    lang: Lang,
    package: Option<&str>,
    scope_chain: &[String],
    short_name: &str,
) -> (String, String) {
    let sep = lang.separator();
    let local = if scope_chain.is_empty() {
        short_name.to_string()
    } else {
        format!("{}{}{}", scope_chain.join(sep), sep, short_name)
    };

    let full = match (lang, package) {
        (Lang::Ts | Lang::Tsx | Lang::Js, Some(p)) if !p.is_empty() => {
            format!("{p}#{local}")
        }
        (Lang::Go, Some(p)) if !p.is_empty() && p != "." => {
            let pkg_short = p.rsplit('/').next().unwrap_or(p);
            format!("{pkg_short}.{local}")
        }
        (Lang::C | Lang::Cpp, _) => local.clone(),
        (_, Some(p)) if !p.is_empty() => format!("{p}{sep}{local}"),
        _ => local.clone(),
    };

    (full, local)
}

pub fn rust_module_path(rel_path: &str) -> String {
    let norm = rel_path.replace('\\', "/");
    // Locate `/src/` inside workspace crates or top-level `src/`
    let (crate_prefix, after_src) = if let Some(idx) = norm.find("/src/") {
        let dir = &norm[..idx];
        let crate_name = dir
            .rsplit('/')
            .next()
            .unwrap_or("crate")
            .replace('-', "_");
        (crate_name, &norm[idx + 5..])
    } else if let Some(rest) = norm.strip_prefix("src/") {
        ("crate".to_string(), rest)
    } else {
        ("crate".to_string(), norm.as_str())
    };

    let without_ext = after_src.strip_suffix(".rs").unwrap_or(after_src);
    let cleaned = if without_ext == "lib" || without_ext == "main" {
        ""
    } else if let Some(s) = without_ext.strip_suffix("/mod") {
        s
    } else {
        without_ext
    };

    if cleaned.is_empty() {
        crate_prefix
    } else {
        format!("{crate_prefix}::{}", cleaned.replace('/', "::"))
    }
}

/// Optional helper: read crate name from nearest Cargo.toml if present.
pub fn rust_crate_name_from_disk(repo_root: &Path, rel_path: &str) -> Option<String> {
    let norm = rel_path.replace('\\', "/");
    let cargo_path = if let Some(idx) = norm.find("/src/") {
        repo_root.join(&norm[..idx]).join("Cargo.toml")
    } else {
        repo_root.join("Cargo.toml")
    };
    let text = fs::read_to_string(cargo_path).ok()?;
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
                        return Some(name.replace('-', "_"));
                    }
                }
            }
        }
    }
    None
}

fn python_module_path(rel_path: &str) -> String {
    let norm = rel_path.replace('\\', "/");
    let stripped = norm.strip_prefix("src/").unwrap_or(&norm);
    let no_ext = stripped
        .strip_suffix(".pyi")
        .or_else(|| stripped.strip_suffix(".py"))
        .unwrap_or(stripped);
    let cleaned = if no_ext == "__init__" {
        ""
    } else if let Some(s) = no_ext.strip_suffix("/__init__") {
        s
    } else {
        no_ext
    };
    cleaned.replace('/', ".")
}

fn extract_java_package(source: &str) -> Option<String> {
    for line in source.lines().take(50) {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("package ") {
            let pkg = rest.trim().trim_end_matches(';').trim();
            if !pkg.is_empty() {
                return Some(pkg.to_string());
            }
        }
    }
    None
}

fn strip_extension(rel_path: &str) -> &str {
    if let Some((base, ext)) = rel_path.rsplit_once('.') {
        if !ext.contains('/') {
            return base;
        }
    }
    rel_path
}
