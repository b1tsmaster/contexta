use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::doc::{Doc, DocMeta, auto_summary, now_rfc3339};
use crate::error::{CoreError, Result};
use crate::fsutil::write_text_atomic;
use crate::paths::Home;
use crate::registry::Registry;
use crate::uri::Uri;

#[derive(Debug, Clone)]
pub enum Scope {
    Foundation,
    Project(String),
    Repo(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WriteInput {
    pub title: String,
    pub content: String,
    pub kind: Option<String>,
    pub summary: Option<String>,
    pub terms: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub code_refs: Option<Vec<String>>,
    pub status: Option<String>,
    pub author: String,
    pub base_updated: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WriteResult {
    pub uri: String,
    pub created: bool,
    pub updated: String,
}

pub struct Store<'a> {
    pub home: &'a Home,
    pub reg: &'a Registry,
}

impl<'a> Store<'a> {
    pub fn new(home: &'a Home, reg: &'a Registry) -> Self {
        Self { home, reg }
    }

    pub fn scope_root(&self, scope: &Scope) -> Result<PathBuf> {
        match scope {
            Scope::Foundation => Ok(self.home.foundation_dir()),
            Scope::Project(slug) => {
                if self.reg.project(slug).is_none() {
                    return Err(CoreError::NotFound(format!("项目不存在: {slug}")));
                }
                Ok(self.home.project_dir(slug))
            }
            Scope::Repo(id) => {
                let repo = self
                    .reg
                    .repo(id)
                    .ok_or_else(|| CoreError::NotFound(format!("仓库不存在: {id}")))?;
                Ok(repo.knowledge_root(self.home))
            }
        }
    }

    pub fn list(&self, scope: Scope, include_deprecated: bool) -> Result<Vec<DocMeta>> {
        let root = self.scope_root(&scope)?;
        if !root.exists() {
            return Ok(Vec::new());
        }
        let default_gen = match scope {
            Scope::Foundation => "foundation",
            _ => "project",
        };
        let mut docs = Vec::new();
        for entry in WalkDir::new(&root)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                let name = e.file_name().to_string_lossy();
                !name.starts_with('.')
            })
        {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            if !entry.file_type().is_file() {
                continue;
            }
            if entry.path().extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let rel = match entry.path().strip_prefix(&root) {
                Ok(r) => r.to_string_lossy().replace('\\', "/"),
                Err(_) => continue,
            };
            let uri = match &scope {
                Scope::Foundation => Uri::Foundation { rel },
                Scope::Project(slug) => Uri::Project {
                    slug: slug.clone(),
                    rel,
                },
                Scope::Repo(id) => Uri::Repo {
                    id: id.clone(),
                    rel,
                },
            };
            let raw = match fs::read_to_string(entry.path()) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let fallback = entry
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("doc");
            let mut doc = Doc::parse(&raw, fallback, default_gen);
            doc.meta.uri = uri.to_string();
            doc.meta.path = entry.path().to_string_lossy().to_string();

            if !include_deprecated && doc.meta.status == "deprecated" {
                continue;
            }
            docs.push(doc.meta);
        }

        docs.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.uri.cmp(&b.uri)));
        Ok(docs)
    }

    pub fn read(&self, uri: &Uri) -> Result<Doc> {
        let path = uri.to_path(self.home, self.reg)?;
        if !path.exists() {
            return Err(CoreError::NotFound(format!("{uri} 不存在")));
        }
        let raw = fs::read_to_string(&path)?;
        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let default_gen = if matches!(uri, Uri::Foundation { .. }) {
            "foundation"
        } else {
            "project"
        };
        let mut doc = Doc::parse(&raw, fallback, default_gen);
        doc.meta.uri = uri.to_string();
        doc.meta.path = path.to_string_lossy().to_string();
        Ok(doc)
    }

    pub fn read_raw(&self, uri: &Uri) -> Result<(Doc, String)> {
        let path = uri.to_path(self.home, self.reg)?;
        if !path.exists() {
            return Err(CoreError::NotFound(format!("{uri} 不存在")));
        }
        let raw = fs::read_to_string(&path)?;
        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let default_gen = if matches!(uri, Uri::Foundation { .. }) {
            "foundation"
        } else {
            "project"
        };
        let mut doc = Doc::parse(&raw, fallback, default_gen);
        doc.meta.uri = uri.to_string();
        doc.meta.path = path.to_string_lossy().to_string();
        Ok((doc, raw))
    }

    /// Write a document following §7.5.5 semantics.
    pub fn write(&self, uri: &Uri, input: WriteInput) -> Result<WriteResult> {
        if uri.is_foundation_knowledge() {
            return Err(CoreError::Forbidden(
                "禁止直接写入基石层 knowledge/ 目录，请先在项目或仓库层编写，再调用 propose_foundation 提交给用户确认"
                    .to_string(),
            ));
        }

        let path = uri.to_path(self.home, self.reg)?;
        let now = now_rfc3339();
        let existed = path.exists();

        let doc = if existed {
            let old_raw = fs::read_to_string(&path)?;
            let fallback = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("doc");
            let default_gen = if matches!(uri, Uri::Foundation { .. }) {
                "foundation"
            } else {
                "project"
            };
            let mut old = Doc::parse(&old_raw, fallback, default_gen);

            if let Some(ref base) = input.base_updated {
                let current = old.meta.updated.as_deref().unwrap_or("");
                if !base.is_empty() && base != current {
                    return Err(CoreError::Conflict(format!(
                        "文档已被修改（你的 base_updated={base}，当前 updated={current}），请先重新 read_doc"
                    )));
                }
            }

            old.meta.title = input.title;
            if let Some(k) = input.kind {
                old.meta.kind = k;
            }
            if let Some(s) = input.summary {
                old.meta.summary = Some(s);
            } else if old.meta.summary.as_deref().unwrap_or("").is_empty() {
                old.meta.summary = auto_summary(&input.content);
            }
            if let Some(terms) = input.terms {
                old.meta.terms = terms;
            }
            if let Some(tags) = input.tags {
                old.meta.tags = tags;
            }
            if let Some(code_refs) = input.code_refs {
                old.meta.code_refs = code_refs;
            }
            if let Some(status) = input.status {
                old.meta.status = status;
            }
            old.meta.author = Some(input.author);
            if old.meta.created.is_none() {
                old.meta.created = Some(now.clone());
            }
            old.meta.updated = Some(now.clone());
            old.body = input.content.replace("\r\n", "\n");
            old
        } else {
            let default_gen = if matches!(uri, Uri::Foundation { .. }) {
                "foundation"
            } else {
                "project"
            };
            let kind = input.kind.unwrap_or_else(|| {
                if uri.is_foundation_preference() {
                    "preference".to_string()
                } else {
                    "knowledge".to_string()
                }
            });
            let summary = input.summary.or_else(|| auto_summary(&input.content));
            let mut d = Doc::parse("", &input.title, default_gen);
            d.meta.title = input.title;
            d.meta.kind = kind;
            d.meta.summary = summary;
            d.meta.terms = input.terms.unwrap_or_default();
            d.meta.tags = input.tags.unwrap_or_default();
            d.meta.code_refs = input.code_refs.unwrap_or_default();
            d.meta.status = input.status.unwrap_or_else(|| "active".to_string());
            d.meta.generality = default_gen.to_string();
            d.meta.author = Some(input.author);
            d.meta.created = Some(now.clone());
            d.meta.updated = Some(now.clone());
            d.body = input.content.replace("\r\n", "\n");
            d
        };

        write_text_atomic(&path, &doc.to_string_formatted())?;
        Ok(WriteResult {
            uri: uri.to_string(),
            created: !existed,
            updated: now,
        })
    }

    /// Write raw markdown (from desktop UI editor), forcing author = `author` and updating `updated`.
    pub fn write_raw(&self, uri: &Uri, raw: &str, author: &str) -> Result<DocMeta> {
        let path = uri.to_path(self.home, self.reg)?;
        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let default_gen = if matches!(uri, Uri::Foundation { .. }) {
            "foundation"
        } else {
            "project"
        };
        let mut doc = Doc::parse(raw, fallback, default_gen);
        let now = now_rfc3339();
        doc.meta.author = Some(author.to_string());
        if doc.meta.created.is_none() {
            doc.meta.created = Some(now.clone());
        }
        doc.meta.updated = Some(now);
        write_text_atomic(&path, &doc.to_string_formatted())?;
        doc.meta.uri = uri.to_string();
        doc.meta.path = path.to_string_lossy().to_string();
        Ok(doc.meta)
    }

    /// Save a `Doc` directly without altering author (internal use, e.g., reference rewriting).
    pub fn write_doc_exact(&self, uri: &Uri, doc: &Doc) -> Result<()> {
        let path = uri.to_path(self.home, self.reg)?;
        write_text_atomic(&path, &doc.to_string_formatted())
    }

    pub fn deprecate(
        &self,
        uri: &Uri,
        reason: &str,
        replaced_by: Option<&Uri>,
        author: &str,
    ) -> Result<()> {
        let mut doc = self.read(uri)?;
        doc.meta.status = "deprecated".to_string();
        doc.meta.replaced_by = replaced_by.map(|r| r.to_string());
        doc.meta.author = Some(author.to_string());
        doc.meta.updated = Some(now_rfc3339());
        let banner = match replaced_by {
            Some(r) => format!("> ⚠️ 已废弃：{reason}（替代：{r}）\n\n"),
            None => format!("> ⚠️ 已废弃：{reason}\n\n"),
        };
        doc.body = format!("{banner}{}", doc.body.trim_start_matches('\n'));
        self.write_doc_exact(uri, &doc)
    }

    pub fn all_doc_uris(&self) -> Vec<Uri> {
        let mut uris = Vec::new();
        for scope in self.all_scopes() {
            if let Ok(list) = self.list(scope, true) {
                for m in list {
                    if let Ok(u) = Uri::parse(&m.uri) {
                        uris.push(u);
                    }
                }
            }
        }
        uris
    }

    pub fn all_scopes(&self) -> Vec<Scope> {
        let mut scopes = vec![Scope::Foundation];
        for p in &self.reg.projects {
            scopes.push(Scope::Project(p.slug.clone()));
        }
        for r in &self.reg.repos {
            scopes.push(Scope::Repo(r.id.clone()));
        }
        scopes
    }

    /// Replace all occurrences of `old_uri` with `new_uri` in `related`, `replaced_by` and body across the entire KB.
    /// Returns the list of modified document URIs.
    pub fn rewrite_uri_references_with_uris(&self, old_uri: &str, new_uri: &str) -> Result<Vec<String>> {
        let mut changed = Vec::new();
        for uri in self.all_doc_uris() {
            if uri.to_string() == old_uri || uri.to_string() == new_uri {
                continue;
            }
            let Ok(mut doc) = self.read(&uri) else {
                continue;
            };
            let mut modified = false;
            for rel in &mut doc.meta.related {
                if rel == old_uri {
                    *rel = new_uri.to_string();
                    modified = true;
                }
            }
            if doc.meta.replaced_by.as_deref() == Some(old_uri) {
                doc.meta.replaced_by = Some(new_uri.to_string());
                modified = true;
            }
            if doc.body.contains(old_uri) {
                doc.body = doc.body.replace(old_uri, new_uri);
                modified = true;
            }
            if modified {
                self.write_doc_exact(&uri, &doc)?;
                changed.push(uri.to_string());
            }
        }
        Ok(changed)
    }

    /// Replace all occurrences of `old_uri` with `new_uri` in `related` and body across the entire KB.
    /// Returns the number of documents modified.
    pub fn rewrite_uri_references(&self, old_uri: &str, new_uri: &str) -> Result<usize> {
        Ok(self.rewrite_uri_references_with_uris(old_uri, new_uri)?.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn write_semantics() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let repo_dir = tmp.path().join("r1");
        fs::create_dir_all(repo_dir.join(".git")).unwrap();
        Registry::add_repo(&home, &repo_dir, None).unwrap();
        let reg = Registry::load(&home).unwrap();
        let store = Store::new(&home, &reg);

        // Forbidden write to foundation/knowledge/
        let fk = Uri::parse("ctxa://foundation/knowledge/test.md").unwrap();
        let err = store
            .write(
                &fk,
                WriteInput {
                    title: "x".into(),
                    content: "y".into(),
                    author: "codex".into(),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.code(), "FORBIDDEN");

        // Create doc
        let u = Uri::parse("ctxa://repo/r1/knowledge/ipc.md").unwrap();
        let r1 = store
            .write(
                &u,
                WriteInput {
                    title: "IPC".into(),
                    content: "First line body.".into(),
                    author: "codex".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(r1.created);

        let d1 = store.read(&u).unwrap();
        let orig_created = d1.meta.created.clone().unwrap();
        assert_eq!(d1.meta.summary.as_deref(), Some("First line body."));

        // base_updated conflict
        let err = store
            .write(
                &u,
                WriteInput {
                    title: "IPC".into(),
                    content: "new".into(),
                    author: "codex".into(),
                    base_updated: Some("2000-01-01T00:00:00+00:00".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.code(), "CONFLICT");

        // Update preserves created
        let r2 = store
            .write(
                &u,
                WriteInput {
                    title: "IPC v2".into(),
                    content: "updated body".into(),
                    author: "claude-code".into(),
                    base_updated: Some(r1.updated),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!r2.created);
        let d2 = store.read(&u).unwrap();
        assert_eq!(d2.meta.created.as_deref(), Some(orig_created.as_str()));
    }
}
