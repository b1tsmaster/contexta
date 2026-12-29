use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_yml::{Mapping, Value};

pub const REPO_MD: &str = include_str!("templates/repo.md");
pub const TECH_STACK_MD: &str = include_str!("templates/tech-stack.md");
pub const FEATURES_MD: &str = include_str!("templates/features.md");
pub const STRUCTURE_MD: &str = include_str!("templates/structure.md");
pub const GLOSSARY_MD: &str = include_str!("templates/glossary.md");
pub const PROJECT_MD: &str = include_str!("templates/project.md");
pub const ROADMAP_MD: &str = include_str!("templates/roadmap.md");
pub const ARCHITECTURE_MD: &str = include_str!("templates/architecture.md");
pub const FOUNDATION_README: &str = include_str!("templates/foundation-readme.md");
pub const CODING_STYLE: &str = include_str!("templates/coding-style.md");

pub fn render_name(tpl: &str, name: &str) -> String {
    tpl.replace("{{name}}", name)
}

pub fn now_rfc3339() -> String {
    Local::now().to_rfc3339()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocMeta {
    pub uri: String,
    pub title: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub terms: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub status: String,
    pub generality: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(default)]
    pub related: Vec<String>,
    #[serde(default)]
    pub code_refs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct Doc {
    pub meta: DocMeta,
    pub extra: Mapping,
    pub body: String,
}

impl Doc {
    pub fn new_template(
        title: &str,
        kind: &str,
        generality: &str,
        summary: &str,
        body: &str,
    ) -> Self {
        let now = now_rfc3339();
        Self {
            meta: DocMeta {
                uri: String::new(),
                title: title.to_string(),
                kind: kind.to_string(),
                summary: if summary.is_empty() {
                    None
                } else {
                    Some(summary.to_string())
                },
                terms: Vec::new(),
                tags: Vec::new(),
                status: "draft".to_string(),
                generality: generality.to_string(),
                author: Some("user".to_string()),
                created: Some(now.clone()),
                updated: Some(now),
                related: Vec::new(),
                code_refs: Vec::new(),
                replaced_by: None,
                path: String::new(),
            },
            extra: Mapping::new(),
            body: body.replace("\r\n", "\n"),
        }
    }

    /// Parse Markdown with optional YAML frontmatter. Tolerant to missing or malformed frontmatter.
    pub fn parse(raw: &str, fallback_title: &str, default_generality: &str) -> Doc {
        let normalized = raw.replace("\r\n", "\n");
        let (yaml_opt, body) = split_frontmatter(&normalized);

        let mut mapping = Mapping::new();
        if let Some(yaml) = yaml_opt {
            match serde_yml::from_str::<Mapping>(yaml) {
                Ok(m) => mapping = m,
                Err(e) => {
                    tracing::warn!("YAML frontmatter 解析失败（将使用默认值）: {e}");
                }
            }
        }

        let body_str = body.to_string();
        let title = pop_string(&mut mapping, "title")
            .or_else(|| first_h1(&body_str))
            .unwrap_or_else(|| fallback_title.to_string());
        let kind = pop_string(&mut mapping, "kind").unwrap_or_else(|| "knowledge".to_string());
        let summary = pop_string(&mut mapping, "summary");
        let terms = pop_string_vec(&mut mapping, "terms");
        let tags = pop_string_vec(&mut mapping, "tags");
        let status = pop_string(&mut mapping, "status").unwrap_or_else(|| "active".to_string());
        let generality = pop_string(&mut mapping, "generality")
            .unwrap_or_else(|| default_generality.to_string());
        let author = pop_string(&mut mapping, "author");
        let created = pop_string(&mut mapping, "created");
        let updated = pop_string(&mut mapping, "updated");
        let related = pop_string_vec(&mut mapping, "related");
        let code_refs = pop_string_vec(&mut mapping, "code_refs");
        let replaced_by = pop_string(&mut mapping, "replaced_by");

        Doc {
            meta: DocMeta {
                uri: String::new(),
                title,
                kind,
                summary,
                terms,
                tags,
                status,
                generality,
                author,
                created,
                updated,
                related,
                code_refs,
                replaced_by,
                path: String::new(),
            },
            extra: mapping,
            body: body_str,
        }
    }

    /// Serialize frontmatter (preserving unknown fields) + body.
    pub fn to_string_formatted(&self) -> String {
        let mut m = Mapping::new();
        m.insert(key("title"), Value::String(self.meta.title.clone()));
        m.insert(key("kind"), Value::String(self.meta.kind.clone()));
        if let Some(ref s) = self.meta.summary {
            if !s.is_empty() {
                m.insert(key("summary"), Value::String(s.clone()));
            }
        }
        if !self.meta.terms.is_empty() {
            m.insert(key("terms"), to_yaml_seq(&self.meta.terms));
        }
        if !self.meta.tags.is_empty() {
            m.insert(key("tags"), to_yaml_seq(&self.meta.tags));
        }
        m.insert(key("status"), Value::String(self.meta.status.clone()));
        m.insert(
            key("generality"),
            Value::String(self.meta.generality.clone()),
        );
        if let Some(ref a) = self.meta.author {
            m.insert(key("author"), Value::String(a.clone()));
        }
        if let Some(ref c) = self.meta.created {
            m.insert(key("created"), Value::String(c.clone()));
        }
        if let Some(ref u) = self.meta.updated {
            m.insert(key("updated"), Value::String(u.clone()));
        }
        if !self.meta.related.is_empty() {
            m.insert(key("related"), to_yaml_seq(&self.meta.related));
        }
        if !self.meta.code_refs.is_empty() {
            m.insert(key("code_refs"), to_yaml_seq(&self.meta.code_refs));
        }
        if let Some(ref rb) = self.meta.replaced_by {
            if !rb.is_empty() {
                m.insert(key("replaced_by"), Value::String(rb.clone()));
            }
        }
        for (k, v) in &self.extra {
            if !m.contains_key(k) {
                m.insert(k.clone(), v.clone());
            }
        }

        let yaml = serde_yml::to_string(&m).unwrap_or_default();
        let yaml = yaml.trim_end_matches('\n');
        let body = self.body.trim_start_matches('\n');
        if body.is_empty() {
            format!("---\n{yaml}\n---\n")
        } else {
            format!("---\n{yaml}\n---\n\n{body}")
        }
    }
}

pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let rest = if let Some(r) = text.strip_prefix("---\n") {
        r
    } else {
        return (None, text);
    };

    if let Some(idx) = rest.find("\n---\n") {
        let yaml = &rest[..idx];
        let body = &rest[idx + 5..];
        (Some(yaml), body)
    } else if rest.ends_with("\n---") {
        let yaml = &rest[..rest.len() - 4];
        (Some(yaml), "")
    } else if let Some(body) = rest.strip_prefix("---\n") {
        (Some(""), body)
    } else {
        (None, text)
    }
}

pub fn auto_summary(body: &str) -> Option<String> {
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty()
            || t.starts_with('#')
            || t.starts_with("<!--")
            || t.starts_with("```")
            || t.starts_with('|')
        {
            continue;
        }
        let cleaned = t
            .trim_start_matches(|c: char| c == '-' || c == '*' || c == '>' || c.is_whitespace());
        if !cleaned.is_empty() {
            let truncated: String = cleaned.chars().take(80).collect();
            return Some(truncated);
        }
    }
    None
}

fn first_h1(body: &str) -> Option<String> {
    for line in body.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("# ") {
            let h = rest.trim();
            if !h.is_empty() {
                return Some(h.to_string());
            }
        }
    }
    None
}

fn key(s: &str) -> Value {
    Value::String(s.to_string())
}

fn pop_string(m: &mut Mapping, k: &str) -> Option<String> {
    let v = m.remove(&key(k))?;
    match v {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn pop_string_vec(m: &mut Mapping, k: &str) -> Vec<String> {
    match m.remove(&key(k)) {
        Some(Value::Sequence(seq)) => seq
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => vec![s],
        _ => Vec::new(),
    }
}

fn to_yaml_seq(items: &[String]) -> Value {
    Value::Sequence(items.iter().map(|s| Value::String(s.clone())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_roundtrip_preserves_unknown_fields() {
        let raw = r#"---
title: 测试文档
kind: decision
repo_id: contexta
custom_field: keep-me
nested:
  a: 1
---

# 标题

正文内容。
"#;
        let doc = Doc::parse(raw, "fallback", "project");
        assert_eq!(doc.meta.title, "测试文档");
        assert_eq!(doc.meta.kind, "decision");
        assert!(doc.extra.contains_key(&Value::String("repo_id".into())));
        assert!(doc.extra.contains_key(&Value::String("custom_field".into())));
        let out = doc.to_string_formatted();
        let reparsed = Doc::parse(&out, "fallback", "project");
        assert_eq!(
            reparsed.extra.get(&Value::String("custom_field".into())),
            Some(&Value::String("keep-me".into()))
        );
        assert!(reparsed.body.contains("正文内容。"));
    }

    #[test]
    fn doc_without_frontmatter() {
        let raw = "# 没有 Frontmatter\n\n随便写点什么。";
        let doc = Doc::parse(raw, "fallback", "project");
        assert_eq!(doc.meta.title, "没有 Frontmatter");
        assert_eq!(doc.meta.kind, "knowledge");
        assert_eq!(doc.meta.status, "active");
        assert_eq!(doc.meta.generality, "project");
    }
}
