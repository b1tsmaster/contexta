use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Query};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    Ts,
    Tsx,
    Js,
    Python,
    Go,
    Java,
    C,
    Cpp,
}

impl Lang {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Some(Lang::Rust),
            "ts" | "mts" | "cts" => Some(Lang::Ts),
            "tsx" => Some(Lang::Tsx),
            "js" | "mjs" | "cjs" | "jsx" => Some(Lang::Js),
            "py" | "pyi" => Some(Lang::Python),
            "go" => Some(Lang::Go),
            "java" => Some(Lang::Java),
            "c" => Some(Lang::C),
            // .h uses C++ grammar per RELATION_INDEX.md §9.2
            "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h" | "ipp" | "inl" => {
                Some(Lang::Cpp)
            }
            _ => None,
        }
    }

    pub fn from_str_name(s: &str) -> Option<Self> {
        match s {
            "rust" => Some(Lang::Rust),
            "ts" => Some(Lang::Ts),
            "tsx" => Some(Lang::Tsx),
            "js" => Some(Lang::Js),
            "python" => Some(Lang::Python),
            "go" => Some(Lang::Go),
            "java" => Some(Lang::Java),
            "c" => Some(Lang::C),
            "cpp" => Some(Lang::Cpp),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Ts => "ts",
            Lang::Tsx => "tsx",
            Lang::Js => "js",
            Lang::Python => "python",
            Lang::Go => "go",
            Lang::Java => "java",
            Lang::C => "c",
            Lang::Cpp => "cpp",
        }
    }

    pub fn ts_language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::Ts => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Js => tree_sitter_javascript::LANGUAGE.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::Java => tree_sitter_java::LANGUAGE.into(),
            Lang::C => tree_sitter_c::LANGUAGE.into(),
            Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        }
    }

    pub fn query_source(self) -> &'static str {
        match self {
            Lang::Rust => include_str!("queries/rust.scm"),
            Lang::Ts => include_str!("queries/typescript.scm"),
            Lang::Tsx => include_str!("queries/tsx.scm"),
            Lang::Js => include_str!("queries/javascript.scm"),
            Lang::Python => include_str!("queries/python.scm"),
            Lang::Go => include_str!("queries/go.scm"),
            Lang::Java => include_str!("queries/java.scm"),
            Lang::C => include_str!("queries/c.scm"),
            Lang::Cpp => include_str!("queries/cpp.scm"),
        }
    }

    pub fn query(self) -> &'static Query {
        macro_rules! cached_query {
            ($cell:ident, $lang:expr) => {{
                static $cell: OnceLock<Query> = OnceLock::new();
                $cell.get_or_init(|| {
                    let lang = $lang;
                    Query::new(&lang.ts_language(), lang.query_source()).unwrap_or_else(|e| {
                        panic!("invalid tree-sitter query for {}: {e}", lang.as_str())
                    })
                })
            }};
        }
        match self {
            Lang::Rust => cached_query!(Q_RUST, Lang::Rust),
            Lang::Ts => cached_query!(Q_TS, Lang::Ts),
            Lang::Tsx => cached_query!(Q_TSX, Lang::Tsx),
            Lang::Js => cached_query!(Q_JS, Lang::Js),
            Lang::Python => cached_query!(Q_PY, Lang::Python),
            Lang::Go => cached_query!(Q_GO, Lang::Go),
            Lang::Java => cached_query!(Q_JAVA, Lang::Java),
            Lang::C => cached_query!(Q_C, Lang::C),
            Lang::Cpp => cached_query!(Q_CPP, Lang::Cpp),
        }
    }

    pub fn separator(self) -> &'static str {
        match self {
            Lang::Rust | Lang::C | Lang::Cpp => "::",
            Lang::Ts | Lang::Tsx | Lang::Js | Lang::Python | Lang::Go | Lang::Java => ".",
        }
    }

    pub fn is_supported_ext(path: &Path) -> bool {
        Self::from_path(path).is_some()
    }
}
