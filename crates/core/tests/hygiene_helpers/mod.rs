use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const MAX_PROD_FN_LINES: usize = 60;

pub(crate) fn collect_files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !matches!(name, "target" | ".git" | "dist") {
                collect_files(&path, exts, out);
            }
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && exts.contains(&ext)
        {
            out.push(path);
        }
    }
}

pub(crate) fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(crate) fn collect_cfg_test_module_files(root: &Path) -> HashSet<PathBuf> {
    let mut test_only = HashSet::new();
    let Ok(entries) = fs::read_dir(root.join("crates")) else {
        return test_only;
    };
    for entry in entries.flatten() {
        let src_dir = entry.path().join("src");
        let Ok(content) = fs::read_to_string(src_dir.join("lib.rs")) else {
            continue;
        };
        let mut pending = false;
        for line in content.lines() {
            let t = line.trim();
            if t.starts_with("#[cfg(test)]") {
                pending = true;
            } else if pending {
                if let Some(rest) = t.strip_prefix("mod ") {
                    let name = rest.trim_end_matches(';').trim();
                    test_only.insert(src_dir.join(format!("{name}.rs")));
                }
                if !t.starts_with("#[") && !t.is_empty() {
                    pending = false;
                }
            }
        }
    }
    test_only
}

pub(crate) fn extract_workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_pkg = false;
    for line in cargo_toml.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_pkg = t == "[workspace.package]";
        } else if in_pkg
            && let Some(rest) = t.strip_prefix("version")
            && let Some(val) = rest.trim().strip_prefix('=')
        {
            return Some(val.trim().trim_matches('"').to_owned());
        }
    }
    None
}

pub(crate) fn scan_overlong_prod_fns(source: &str) -> Vec<(String, usize, usize)> {
    let (mut violations, mut depth, mut in_block) = (Vec::new(), 0_i32, false);
    let (mut skip_depth, mut pending_test) = (None::<i32>, false);
    let mut pending_fn: Option<(String, usize, i32)> = None;
    let mut active_fn: Option<(String, usize, i32)> = None;

    for (idx, raw) in source.lines().enumerate() {
        let line_no = idx + 1;
        let code = sanitize_rust_line(raw, &mut in_block);
        let t = code.trim();
        if skip_depth.is_none() {
            if t.starts_with("#[cfg(test)]")
                || t.starts_with("#[test]")
                || t.starts_with("#[tokio::test")
            {
                pending_test = true;
            } else if pending_test && !t.starts_with("#[") && !t.is_empty() {
                if code.contains('{') {
                    skip_depth = Some(depth);
                    pending_test = false;
                } else if t.ends_with(';') {
                    pending_test = false;
                }
            }
        }
        if skip_depth.is_none()
            && active_fn.is_none()
            && pending_fn.is_none()
            && let Some(name) = extract_fn_name(t)
        {
            pending_fn = Some((name, line_no, depth));
        }
        let mut entered = false;
        for ch in code.chars() {
            match ch {
                '{' => {
                    if skip_depth.is_none()
                        && let Some(f) = pending_fn.take()
                    {
                        active_fn = Some(f);
                        entered = true;
                    }
                    depth += 1;
                }
                '}' => {
                    depth -= 1;
                    if skip_depth.is_some_and(|target| depth <= target) {
                        skip_depth = None;
                    }
                    if let Some((name, start, base)) = active_fn.as_ref()
                        && depth == *base
                    {
                        let len = line_no - start + 1;
                        if len > MAX_PROD_FN_LINES {
                            violations.push((name.clone(), *start, len));
                        }
                        active_fn = None;
                    }
                }
                ';' if !entered && pending_fn.is_some() => pending_fn = None,
                _ => {}
            }
        }
    }
    violations
}

fn extract_fn_name(trimmed: &str) -> Option<String> {
    if trimmed.starts_with("type ") || trimmed.starts_with("//") {
        return None;
    }
    let rest = strip_fn_modifiers(trimmed);
    let after_fn = rest.strip_prefix("fn ")?;
    let name: String = after_fn
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

fn strip_fn_modifiers(mut s: &str) -> &str {
    loop {
        let trimmed = s.trim_start();
        if let Some(after_pub) = trimmed.strip_prefix("pub") {
            if let Some(rest) = after_pub.strip_prefix(' ') {
                s = rest;
                continue;
            }
            if let Some(in_paren) = after_pub.strip_prefix('(')
                && let Some((_, rest)) = in_paren.split_once(')')
            {
                s = rest;
                continue;
            }
        }
        if let Some(rest) = trimmed
            .strip_prefix("const ")
            .or_else(|| trimmed.strip_prefix("async "))
            .or_else(|| trimmed.strip_prefix("unsafe "))
        {
            s = rest;
            continue;
        }
        return trimmed;
    }
}

pub(crate) fn scan_complexity_allows(source: &str) -> Vec<(usize, String)> {
    let mut violations = Vec::new();
    let mut in_block = false;
    let mut depth = 0_i32;
    let mut skip_depth = None::<i32>;
    let mut pending_test = false;

    for (idx, raw) in source.lines().enumerate() {
        let code = sanitize_rust_line(raw, &mut in_block);
        let t = code.trim();
        if skip_depth.is_none() {
            if t.starts_with("#[cfg(test)]") {
                pending_test = true;
            } else if pending_test && !t.starts_with("#[") && !t.is_empty() {
                if code.contains('{') {
                    skip_depth = Some(depth);
                }
                pending_test = false;
            }
            if raw.contains("clippy::too_many_arguments") || raw.contains("clippy::too_many_lines")
            {
                violations.push((idx + 1, raw.trim().to_owned()));
            }
        }
        for ch in code.chars() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if skip_depth.is_some_and(|target| depth <= target) {
                        skip_depth = None;
                    }
                }
                _ => {}
            }
        }
    }
    violations
}

fn sanitize_rust_line(line: &str, in_block: &mut bool) -> String {
    let b = line.as_bytes();
    let (mut out, mut i) = (String::with_capacity(line.len()), 0);
    while i < b.len() {
        if *in_block {
            if i + 1 < b.len() && b[i] == b'*' && b[i + 1] == b'/' {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'/' {
            break;
        }
        if i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'*' {
            *in_block = true;
            i += 2;
            continue;
        }
        if b[i] == b'"' {
            i += 1;
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                } else if b[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if b[i] == b'\'' {
            if i + 2 < b.len() && b[i + 1] == b'\\' {
                if let Some(rel) = b[i + 2..].iter().position(|&c| c == b'\'') {
                    i += 3 + rel;
                    continue;
                }
            } else if i + 2 < b.len() && b[i + 2] == b'\'' {
                i += 3;
                continue;
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}
