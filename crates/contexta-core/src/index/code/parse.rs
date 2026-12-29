use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use streaming_iterator::StreamingIterator;
use tree_sitter::{Node, ParseOptions, Parser, QueryCursor};

use crate::index::code::lang::Lang;
use crate::index::code::qualify::{build_qualname, compute_package};

const PARSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseStatus {
    Ok,
    Partial,
    Error,
}

impl ParseStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ParseStatus::Ok => "ok",
            ParseStatus::Partial => "partial",
            ParseStatus::Error => "error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedSymbol {
    pub kind: &'static str,
    pub name: String,
    pub local_key: String, // e.g. `Store::list` (stripped of module prefix)
    pub qualname: String,  // full qualname for search/display
    pub parent: Option<usize>,
    pub start_line: u32,
    pub end_line: u32,
    pub signature: Option<String>,
    pub doc_comment: Option<String>,
    pub exported: bool,
    // Internal byte span for parent/enclosing-symbol computation
    start_byte: usize,
    end_byte: usize,
}

#[derive(Debug, Clone)]
pub struct ParsedRef {
    pub rel: &'static str, // calls | references | imports | extends | implements
    pub name: String,
    pub qual_hint: Option<String>,
    pub import_path: Option<String>,
    pub from_symbol: Option<usize>,
    pub line: u32,
    start_byte: usize,
}

#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub lang: Lang,
    pub package: Option<String>,
    pub symbols: Vec<ParsedSymbol>,
    pub refs: Vec<ParsedRef>,
    pub status: ParseStatus,
    pub parse_ms: i64,
}

thread_local! {
    static PARSERS: RefCell<HashMap<Lang, Parser>> = RefCell::new(HashMap::new());
}

pub fn parse_source(lang: Lang, rel_path: &str, source: &str) -> ParsedFile {
    let start = Instant::now();
    let deadline = start + PARSE_TIMEOUT;

    let tree = PARSERS.with(|cell| {
        let mut map = cell.borrow_mut();
        let parser = map.entry(lang).or_insert_with(|| {
            let mut p = Parser::new();
            let _ = p.set_language(&lang.ts_language());
            p
        });
        let mut cb = |_state: &tree_sitter::ParseState| {
            if Instant::now() >= deadline {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        };
        let opts = ParseOptions::new().progress_callback(&mut cb);
        parser.parse_with_options(
            &mut |byte, _pos| {
                let b = source.as_bytes();
                if byte < b.len() { &b[byte..] } else { &[] }
            },
            None,
            Some(opts),
        )
    });

    let Some(tree) = tree else {
        return ParsedFile {
            lang,
            package: compute_package(lang, rel_path, source),
            symbols: Vec::new(),
            refs: Vec::new(),
            status: ParseStatus::Error,
            parse_ms: start.elapsed().as_millis() as i64,
        };
    };

    let root = tree.root_node();
    let status = if root.has_error() {
        ParseStatus::Partial
    } else {
        ParseStatus::Ok
    };
    let package = compute_package(lang, rel_path, source);
    let src_bytes = source.as_bytes();
    let query = lang.query();
    let capture_names = query.capture_names();

    let mut raw_defs: Vec<(usize, usize, &'static str, String, Node, Option<String>, Option<String>, bool, usize)> =
        Vec::new();
    let mut raw_scopes: Vec<(usize, usize, String)> = Vec::new();
    let mut raw_refs: Vec<ParsedRef> = Vec::new();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, root, src_bytes);

    while let Some(m) = matches.next() {
        let mut def_node: Option<(Node, &'static str)> = None;
        let mut name_node: Option<Node> = None;
        let mut scope_node: Option<Node> = None;
        let mut ref_kind: Option<(&'static str, Node)> = None;
        let mut import_path_node: Option<Node> = None;
        let mut import_node: Option<Node> = None;

        for cap in m.captures() {
            let cap_name = capture_names[cap.index as usize];
            if let Some(kind) = cap_name.strip_prefix("definition.") {
                def_node = Some((cap.node, static_sym_kind(kind)));
            } else if cap_name == "name" {
                name_node = Some(cap.node);
            } else if cap_name == "scope" {
                scope_node = Some(cap.node);
            } else if cap_name == "reference.call" {
                ref_kind = Some(("calls", cap.node));
            } else if cap_name == "reference.type" {
                ref_kind = Some(("references", cap.node));
            } else if cap_name == "reference.extends" {
                ref_kind = Some(("extends", cap.node));
            } else if cap_name == "reference.implements" {
                ref_kind = Some(("implements", cap.node));
            } else if cap_name == "reference.import" {
                import_node = Some(cap.node);
            } else if cap_name == "import.path" {
                import_path_node = Some(cap.node);
            }
        }

        if let Some((dn, sym_kind)) = def_node {
            if let Some(nn) = name_node {
                let name = node_text(nn, src_bytes).trim().to_string();
                if !name.is_empty() {
                    let sig = extract_signature(dn, src_bytes);
                    let doc = extract_doc_comment(lang, dn, src_bytes);
                    let exported = is_exported(lang, rel_path, dn, &name, src_bytes);
                    let arity = estimate_param_count(dn, src_bytes);
                    raw_defs.push((
                        dn.start_byte(),
                        dn.end_byte(),
                        sym_kind,
                        name,
                        dn,
                        sig,
                        doc,
                        exported,
                        arity,
                    ));
                }
            }
        } else if let Some(sn) = scope_node {
            let scope_name = match lang {
                Lang::Go => extract_go_receiver_type(sn, src_bytes),
                _ => name_node.map(|n| clean_scope_name(node_text(n, src_bytes))),
            };
            if let Some(sc) = scope_name {
                if !sc.is_empty() {
                    // For Go method_declaration, scope covers the method body only
                    raw_scopes.push((sn.start_byte(), sn.end_byte(), sc));
                }
            }
        }

        if let Some(imp_path_node) = import_path_node {
            let raw_path = node_text(imp_path_node, src_bytes).trim().to_string();
            let line = imp_path_node.start_position().row as u32 + 1;
            let start_byte = import_node.unwrap_or(imp_path_node).start_byte();
            let short = raw_path
                .trim_matches(['"', '\'', '<', '>'])
                .rsplit(&['/', ':', '.'][..])
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();
            raw_refs.push(ParsedRef {
                rel: "imports",
                name: short,
                qual_hint: None,
                import_path: Some(raw_path),
                from_symbol: None,
                line,
                start_byte,
            });
        } else if let Some((rel, rn)) = ref_kind {
            let target_node = name_node.unwrap_or(rn);
            let raw_name = node_text(target_node, src_bytes).trim().to_string();
            let name = strip_generic_args(&raw_name)
                .rsplit(&[':', '.'][..])
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();
            if !name.is_empty() {
                let qual_hint = extract_qual_hint(rn, target_node, src_bytes);
                let line = target_node.start_position().row as u32 + 1;
                raw_refs.push(ParsedRef {
                    rel,
                    name,
                    qual_hint,
                    import_path: None,
                    from_symbol: None,
                    line,
                    start_byte: target_node.start_byte(),
                });
            }
        }
    }

    // Deduplicate definitions that share exact (start_byte, name)
    raw_defs.sort_by_key(|d| (d.0, std::cmp::Reverse(d.1)));
    raw_defs.dedup_by(|a, b| a.0 == b.0 && a.3 == b.3);

    // Build parent index using a stack of enclosing symbol spans (O(n))
    let mut symbols: Vec<ParsedSymbol> = Vec::with_capacity(raw_defs.len());
    let mut span_stack: Vec<usize> = Vec::new();
    let mut local_key_counts: HashMap<String, usize> = HashMap::new();
    let mut used_local_keys: HashMap<String, usize> = HashMap::new();

    // First pass: determine parent & scope chain
    let mut raw_meta: Vec<(Option<usize>, Vec<String>, usize)> = Vec::with_capacity(raw_defs.len());
    for (sb, eb, _kind, name, _node, _sig, _doc, _exp, arity) in &raw_defs {
        while let Some(&top) = span_stack.last() {
            let (_, top_eb, _, _, _, _, _, _, _) = raw_defs[top];
            if top_eb < *sb {
                span_stack.pop();
            } else {
                break;
            }
        }
        let parent = span_stack.last().copied();
        let mut chain: Vec<String> = Vec::new();
        // Include enclosing @scope nodes (Rust `impl`, C++ `namespace`)
        let mut matching_scopes: Vec<(usize, &String)> = raw_scopes
            .iter()
            .filter(|(sc_s, sc_e, _)| *sc_s <= *sb && *sc_e >= *eb)
            .map(|(sc_s, sc_e, sc_n)| (sc_e - sc_s, sc_n))
            .collect();
        matching_scopes.sort_by_key(|(len, _)| std::cmp::Reverse(*len));
        for (_, sc_n) in matching_scopes {
            if chain.last() != Some(sc_n) {
                chain.push(sc_n.clone());
            }
        }
        // Include enclosing class/struct/trait/module symbols
        for &anc_idx in &span_stack {
            let anc_kind = raw_defs[anc_idx].2;
            if matches!(
                anc_kind,
                "class" | "struct" | "interface" | "trait" | "enum" | "module"
            ) {
                let anc_name = &raw_defs[anc_idx].3;
                if chain.last() != Some(anc_name) {
                    chain.push(anc_name.clone());
                }
            }
        }
        let (_, base_local) = build_qualname(lang, package.as_deref(), &chain, name);
        *local_key_counts.entry(base_local).or_insert(0) += 1;
        raw_meta.push((parent, chain, *arity));
        span_stack.push(raw_meta.len() - 1);
    }

    // Second pass: finalize ParsedSymbol with overload disambiguation (§5.1)
    for (idx, ((sb, eb, kind, name, node, sig, doc, exported, _), (parent, chain, arity))) in
        raw_defs.into_iter().zip(raw_meta.into_iter()).enumerate()
    {
        let (qualname, base_local) = build_qualname(lang, package.as_deref(), &chain, &name);
        let local_key = if local_key_counts.get(&base_local).copied().unwrap_or(0) > 1 {
            let with_arity = format!("{base_local}~{arity}");
            let count = used_local_keys.entry(with_arity.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                with_arity
            } else {
                format!("{with_arity}~{}", *count)
            }
        } else {
            let count = used_local_keys.entry(base_local.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                base_local
            } else {
                format!("{base_local}~{}", *count)
            }
        };

        let _ = idx;
        symbols.push(ParsedSymbol {
            kind,
            name,
            local_key,
            qualname,
            parent,
            start_line: node.start_position().row as u32 + 1,
            end_line: node.end_position().row as u32 + 1,
            signature: sig,
            doc_comment: doc,
            exported,
            start_byte: sb,
            end_byte: eb,
        });
    }

    // Compute enclosing `from_symbol` for each ref using a stack scan (O(n log n))
    raw_refs.sort_by_key(|r| r.start_byte);
    let mut sym_idx = 0usize;
    let mut active: Vec<usize> = Vec::new();
    for r in &mut raw_refs {
        while sym_idx < symbols.len() && symbols[sym_idx].start_byte <= r.start_byte {
            active.push(sym_idx);
            sym_idx += 1;
        }
        active.retain(|&i| symbols[i].end_byte >= r.start_byte);
        // Smallest containing span is the enclosing symbol
        r.from_symbol = active
            .iter()
            .copied()
            .min_by_key(|&i| symbols[i].end_byte - symbols[i].start_byte);
    }

    // Drop duplicate self-referential type_identifier captures on definition names
    raw_refs.retain(|r| {
        if r.rel != "references" {
            return true;
        }
        if let Some(fs) = r.from_symbol {
            let sym = &symbols[fs];
            if sym.name == r.name && sym.start_line == r.line {
                return false;
            }
        }
        true
    });

    ParsedFile {
        lang,
        package,
        symbols,
        refs: raw_refs,
        status,
        parse_ms: start.elapsed().as_millis() as i64,
    }
}

fn static_sym_kind(s: &str) -> &'static str {
    match s {
        "function" => "function",
        "method" => "method",
        "class" => "class",
        "struct" => "struct",
        "interface" => "interface",
        "trait" => "trait",
        "enum" => "enum",
        "type" => "type",
        "const" => "const",
        "var" => "var",
        "module" => "module",
        "macro" => "macro",
        "field" => "field",
        _ => "function",
    }
}

fn node_text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or("")
}

fn strip_generic_args(s: &str) -> &str {
    s.split('<').next().unwrap_or(s).trim()
}

fn clean_scope_name(raw: &str) -> String {
    let no_gen = strip_generic_args(raw);
    let cleaned = no_gen
        .trim_start_matches('&')
        .trim_start_matches("mut ")
        .trim();
    cleaned
        .rsplit("::")
        .next()
        .unwrap_or(cleaned)
        .to_string()
}

fn extract_go_receiver_type(node: Node, src: &[u8]) -> Option<String> {
    let txt = node_text(node, src);
    let inner = txt.trim().trim_matches(|c| c == '(' || c == ')');
    let last = inner.split_whitespace().last()?;
    Some(last.trim_start_matches('*').to_string())
}

fn extract_signature(node: Node, src: &[u8]) -> Option<String> {
    let text = node_text(node, src);
    let first = text.lines().next()?.trim();
    if first.is_empty() {
        return None;
    }
    let truncated: String = first.chars().take(200).collect();
    Some(truncated)
}

fn extract_doc_comment(lang: Lang, node: Node, src: &[u8]) -> Option<String> {
    // Python docstring inside function/class body
    if lang == Lang::Python {
        if let Some(body) = node.child_by_field_name("body") {
            if let Some(first) = body.named_child(0) {
                if first.kind() == "expression_statement" {
                    if let Some(str_node) = first.named_child(0) {
                        if str_node.kind() == "string" {
                            let s = node_text(str_node, src)
                                .trim_matches(['"', '\''])
                                .trim();
                            if !s.is_empty() {
                                return Some(s.chars().take(500).collect());
                            }
                        }
                    }
                }
            }
        }
    }

    // Preceding comment siblings
    let mut lines = Vec::new();
    let mut cur = node.prev_sibling();
    while let Some(sib) = cur {
        let k = sib.kind();
        if k.contains("comment") {
            let txt = node_text(sib, src).trim();
            let cleaned = txt
                .trim_start_matches("///")
                .trim_start_matches("//!")
                .trim_start_matches("/**")
                .trim_start_matches("/*")
                .trim_start_matches("//")
                .trim_end_matches("*/")
                .trim();
            if !cleaned.is_empty() {
                lines.push(cleaned.to_string());
            }
            cur = sib.prev_sibling();
        } else if k == "attribute_item" || k == "decorator" {
            cur = sib.prev_sibling();
        } else {
            break;
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    let joined = lines.join("\n");
    Some(joined.chars().take(500).collect())
}

fn is_exported(lang: Lang, rel_path: &str, node: Node, name: &str, src: &[u8]) -> bool {
    match lang {
        Lang::Rust => {
            for i in 0..node.child_count() {
                if let Some(c) = node.child(i as u32) {
                    if c.kind() == "visibility_modifier" {
                        return true;
                    }
                }
            }
            false
        }
        Lang::Ts | Lang::Tsx | Lang::Js => {
            if let Some(parent) = node.parent() {
                if parent.kind() == "export_statement" {
                    return true;
                }
                if let Some(gp) = parent.parent() {
                    if gp.kind() == "export_statement" {
                        return true;
                    }
                }
            }
            false
        }
        Lang::Python => !name.starts_with('_'),
        Lang::Go => name
            .chars()
            .next()
            .map(|c| c.is_ascii_uppercase())
            .unwrap_or(false),
        Lang::Java => {
            for i in 0..node.child_count() {
                if let Some(c) = node.child(i as u32) {
                    if c.kind() == "modifiers" && node_text(c, src).contains("public") {
                        return true;
                    }
                }
            }
            false
        }
        Lang::C | Lang::Cpp => {
            let lower = rel_path.to_ascii_lowercase();
            if lower.ends_with(".h")
                || lower.ends_with(".hpp")
                || lower.ends_with(".hh")
                || lower.ends_with(".hxx")
            {
                return true;
            }
            let sig = extract_signature(node, src).unwrap_or_default();
            !sig.starts_with("static ")
        }
    }
}

fn estimate_param_count(node: Node, src: &[u8]) -> usize {
    if let Some(params) = node.child_by_field_name("parameters") {
        let mut count = 0usize;
        for i in 0..params.named_child_count() {
            if let Some(c) = params.named_child(i as u32) {
                let k = c.kind();
                if k != "comment" && k != "self_parameter" {
                    count += 1;
                }
            }
        }
        return count;
    }
    let _ = src;
    0
}

fn extract_qual_hint(ref_node: Node, name_node: Node, src: &[u8]) -> Option<String> {
    let target = if ref_node.kind() == "call_expression" || ref_node.kind() == "call" {
        ref_node.child_by_field_name("function").unwrap_or(ref_node)
    } else if ref_node.kind() == "macro_invocation" {
        ref_node.child_by_field_name("macro").unwrap_or(ref_node)
    } else {
        ref_node
    };
    let full = node_text(target, src).trim();
    let name_txt = node_text(name_node, src).trim();

    if let Some(prefix) = full.strip_suffix(name_txt) {
        let trimmed = prefix
            .trim_end_matches(&[':', '.', '-'][..])
            .trim_end_matches('>');
        if !trimmed.is_empty() && trimmed.len() <= 80 {
            return Some(trimmed.replace("->", ".").replace("::", "."));
        }
    }
    if target.kind() == "method_invocation" {
        if let Some(obj) = target.child_by_field_name("object") {
            let txt = node_text(obj, src).trim();
            if !txt.is_empty() && txt.len() <= 80 {
                return Some(txt.to_string());
            }
        }
    }
    None
}
