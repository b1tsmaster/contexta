use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::error::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoFacts {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub tree: Vec<String>,
    pub manifests: Vec<Manifest>,
    pub languages: Vec<(String, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readme_excerpt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub file: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub deps: Vec<String>,
}

pub fn scan_repo(path: &Path) -> Result<RepoFacts> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo")
        .to_string();
    let remote = git_output(path, &["remote", "get-url", "origin"]);
    let branch = git_output(path, &["rev-parse", "--abbrev-ref", "HEAD"]);

    let mut tree = Vec::new();
    let mut lang_counts: HashMap<String, u32> = HashMap::new();
    let mut manifests = Vec::new();

    let walker = WalkBuilder::new(path)
        .hidden(false)
        .git_ignore(true)
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            n != ".git" && n != "node_modules" && n != "target" && n != ".contexta"
        })
        .build();

    for entry in walker.flatten() {
        let depth = entry.depth();
        if depth == 0 {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(path) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");

        if depth <= 2 && tree.len() < 200 {
            let suffix = if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                "/"
            } else {
                ""
            };
            let indent = "  ".repeat(depth.saturating_sub(1));
            let fname = entry.file_name().to_string_lossy();
            tree.push(format!("{indent}{fname}{suffix}"));
        }

        if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            if let Some(ext) = entry.path().extension().and_then(|s| s.to_str()) {
                if let Some(lang) = ext_to_language(ext) {
                    *lang_counts.entry(lang.to_string()).or_insert(0) += 1;
                }
            }

            if depth <= 2 {
                if let Some(m) = parse_manifest(entry.path(), &rel_str) {
                    manifests.push(m);
                }
            }
        }
    }

    let mut languages: Vec<(String, u32)> = lang_counts.into_iter().collect();
    languages.sort_by(|a, b| b.1.cmp(&a.1));
    languages.truncate(8);

    let readme_excerpt = read_readme_excerpt(path);

    Ok(RepoFacts {
        name,
        remote,
        branch,
        tree,
        manifests,
        languages,
        readme_excerpt,
    })
}

fn git_output(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn ext_to_language(ext: &str) -> Option<&'static str> {
    match ext.to_lowercase().as_str() {
        "rs" => Some("Rust"),
        "ts" | "tsx" => Some("TypeScript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("JavaScript"),
        "py" => Some("Python"),
        "go" => Some("Go"),
        "java" => Some("Java"),
        "kt" | "kts" => Some("Kotlin"),
        "cs" => Some("C#"),
        "cpp" | "cc" | "cxx" | "hpp" => Some("C++"),
        "c" | "h" => Some("C"),
        "rb" => Some("Ruby"),
        "php" => Some("PHP"),
        "dart" => Some("Dart"),
        "swift" => Some("Swift"),
        "vue" => Some("Vue"),
        "css" | "scss" | "less" => Some("CSS"),
        "html" => Some("HTML"),
        "sql" => Some("SQL"),
        _ => None,
    }
}

fn parse_manifest(path: &Path, rel: &str) -> Option<Manifest> {
    let fname = path.file_name()?.to_string_lossy().to_string();
    match fname.as_str() {
        "package.json" => {
            let text = fs::read_to_string(path).ok()?;
            let v: JsonValue = serde_json::from_str(&text).ok()?;
            let name = v.get("name").and_then(|x| x.as_str()).map(|s| s.to_string());
            let mut deps = Vec::new();
            for key in ["dependencies", "devDependencies"] {
                if let Some(obj) = v.get(key).and_then(|x| x.as_object()) {
                    for k in obj.keys() {
                        if deps.len() < 50 {
                            deps.push(k.clone());
                        }
                    }
                }
            }
            Some(Manifest {
                file: rel.to_string(),
                kind: "npm".to_string(),
                name,
                deps,
            })
        }
        "Cargo.toml" => {
            let text = fs::read_to_string(path).ok()?;
            let mut name = None;
            let mut deps = Vec::new();
            let mut section = String::new();
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('[') && t.ends_with(']') {
                    section = t[1..t.len() - 1].to_string();
                    continue;
                }
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                if section == "package" {
                    if let Some(rest) = t.strip_prefix("name") {
                        if let Some((_, val)) = rest.split_once('=') {
                            name = Some(val.trim().trim_matches('"').to_string());
                        }
                    }
                } else if section == "dependencies"
                    || section == "dev-dependencies"
                    || section == "workspace.dependencies"
                {
                    if let Some((k, _)) = t.split_once('=') {
                        let k = k.trim();
                        if !k.is_empty() && deps.len() < 50 {
                            deps.push(k.to_string());
                        }
                    }
                }
            }
            Some(Manifest {
                file: rel.to_string(),
                kind: "cargo".to_string(),
                name,
                deps,
            })
        }
        "pyproject.toml" => Some(Manifest {
            file: rel.to_string(),
            kind: "python".to_string(),
            name: None,
            deps: Vec::new(),
        }),
        "requirements.txt" => {
            let text = fs::read_to_string(path).ok()?;
            let deps = text
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| {
                    l.split(&['=', '>', '<', '[', ';'][..])
                        .next()
                        .unwrap_or(l)
                        .trim()
                        .to_string()
                })
                .take(50)
                .collect();
            Some(Manifest {
                file: rel.to_string(),
                kind: "pip".to_string(),
                name: None,
                deps,
            })
        }
        "go.mod" => {
            let text = fs::read_to_string(path).ok()?;
            let name = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("module ").map(|s| s.trim().to_string()));
            Some(Manifest {
                file: rel.to_string(),
                kind: "go".to_string(),
                name,
                deps: Vec::new(),
            })
        }
        "pom.xml" | "build.gradle" | "build.gradle.kts" => Some(Manifest {
            file: rel.to_string(),
            kind: "jvm".to_string(),
            name: None,
            deps: Vec::new(),
        }),
        "composer.json" => Some(Manifest {
            file: rel.to_string(),
            kind: "composer".to_string(),
            name: None,
            deps: Vec::new(),
        }),
        "Gemfile" => Some(Manifest {
            file: rel.to_string(),
            kind: "bundler".to_string(),
            name: None,
            deps: Vec::new(),
        }),
        "pubspec.yaml" => Some(Manifest {
            file: rel.to_string(),
            kind: "pub".to_string(),
            name: None,
            deps: Vec::new(),
        }),
        _ if fname.ends_with(".csproj") => Some(Manifest {
            file: rel.to_string(),
            kind: "dotnet".to_string(),
            name: None,
            deps: Vec::new(),
        }),
        _ => None,
    }
}

fn read_readme_excerpt(path: &Path) -> Option<String> {
    let entries = fs::read_dir(path).ok()?;
    for e in entries.flatten() {
        let fname = e.file_name().to_string_lossy().to_string();
        if fname.to_lowercase().starts_with("readme") && e.path().is_file() {
            if let Ok(text) = fs::read_to_string(e.path()) {
                let excerpt: String = text.chars().take(3000).collect();
                return Some(excerpt);
            }
        }
    }
    None
}
