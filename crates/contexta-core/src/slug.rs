/// Convert an arbitrary name into a slug matching `^[a-z0-9][a-z0-9-]{0,63}$`.
/// Falls back to `fallback` when the name contains no ASCII alphanumeric characters.
pub fn slugify(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 64 {
        out.truncate(64);
        while out.ends_with('-') {
            out.pop();
        }
    }
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

/// Produce a unique slug by appending `-2`, `-3`, ... on collision.
pub fn unique_slug<F>(base: &str, fallback: &str, exists: F) -> String
where
    F: Fn(&str) -> bool,
{
    let root = slugify(base, fallback);
    if !exists(&root) {
        return root;
    }
    for n in 2..10000 {
        let suffix = format!("-{n}");
        let max_root = 64usize.saturating_sub(suffix.len());
        let trimmed = root[..root.len().min(max_root)].trim_end_matches('-');
        let candidate = format!("{trimmed}{suffix}");
        if !exists(&candidate) {
            return candidate;
        }
    }
    format!("{root}-x")
}

/// Validate `^[a-z0-9][a-z0-9-]{0,63}$`.
pub fn is_valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 {
        return false;
    }
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Normalize a term for deduplication & matching.
pub fn normalize_term(term: &str) -> String {
    term.trim().to_lowercase()
}

/// Simple anchor matching `rehype-slug` / GitHub-style heading anchors.
pub fn heading_anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c > '\u{007f}' {
                Some(c)
            } else if c.is_whitespace() {
                Some('-')
            } else {
                None
            }
        })
        .collect()
}
