#![allow(clippy::too_many_lines)]

mod hygiene_helpers;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use hygiene_helpers::{
    MAX_PROD_FN_LINES, collect_cfg_test_module_files, collect_files, extract_workspace_version,
    rel_path, scan_complexity_allows, scan_overlong_prod_fns,
};

const MAX_FILE_LINES: usize = 400;
const MAX_RULES_MD_LINES: usize = 110;
const FORBIDDEN_VIEW_TOKENS: [&str; 8] = [
    "std::fs",
    "tokio::fs",
    "reqwest",
    "rusqlite",
    "yali_storage",
    "yali_backend",
    "std::process",
    "std::net",
];

type GateResult = Result<(), Box<dyn Error>>;

fn workspace_root() -> Result<PathBuf, Box<dyn Error>> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "crates/core must live two levels under workspace root".into())
}

#[test]
fn gate_max_400_lines_per_rust_file() -> GateResult {
    let root = workspace_root()?;
    let mut files = Vec::new();
    collect_files(&root.join("crates"), &["rs"], &mut files);
    assert!(!files.is_empty());
    let mut bad = Vec::new();
    for path in files {
        let count = fs::read_to_string(&path)?.lines().count();
        if count > MAX_FILE_LINES {
            bad.push(format!(
                "{}: {count} lines (max {MAX_FILE_LINES})",
                rel_path(&root, &path)
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "Files > {MAX_FILE_LINES} lines:\n{}",
        bad.join("\n")
    );
    Ok(())
}

#[test]
fn gate_max_60_lines_per_production_fn() -> GateResult {
    let root = workspace_root()?;
    let test_mods = collect_cfg_test_module_files(&root);
    let mut files = Vec::new();
    collect_files(&root.join("crates"), &["rs"], &mut files);
    let mut bad = Vec::new();
    for path in files {
        let rel = rel_path(&root, &path);
        if !rel.contains("/src/") || test_mods.contains(&path) {
            continue;
        }
        for (name, start, len) in scan_overlong_prod_fns(&fs::read_to_string(&path)?) {
            bad.push(format!(
                "{rel}:{start}: fn `{name}` is {len} lines (max {MAX_PROD_FN_LINES})"
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "Prod fns > {MAX_PROD_FN_LINES} lines:\n{}",
        bad.join("\n")
    );
    Ok(())
}

#[test]
fn gate_no_clippy_complexity_allows_in_prod() -> GateResult {
    let root = workspace_root()?;
    let test_mods = collect_cfg_test_module_files(&root);
    let mut files = Vec::new();
    collect_files(&root.join("crates"), &["rs"], &mut files);
    let mut bad = Vec::new();
    for path in files {
        let rel = rel_path(&root, &path);
        if !rel.contains("/src/") || test_mods_check(&path, &test_mods) {
            continue;
        }
        for (line, text) in scan_complexity_allows(&fs::read_to_string(&path)?) {
            bad.push(format!("{rel}:{line}: forbidden `{text}`"));
        }
    }
    assert!(
        bad.is_empty(),
        "Forbidden Clippy complexity allows in prod:\n{}",
        bad.join("\n")
    );
    Ok(())
}

fn test_mods_check(path: &Path, test_mods: &std::collections::HashSet<PathBuf>) -> bool {
    test_mods.contains(path)
        || path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains("_test"))
}

#[test]
fn gate_zero_doc_comments_outside_core() -> GateResult {
    let root = workspace_root()?;
    let mut files = Vec::new();
    collect_files(&root.join("crates"), &["rs"], &mut files);
    let mut bad = Vec::new();
    for path in files {
        let rel = rel_path(&root, &path);
        if rel.starts_with("crates/core/") {
            continue;
        }
        for (idx, line) in fs::read_to_string(&path)?.lines().enumerate() {
            let t = line.trim_start();
            if (t.starts_with("///") && !t.starts_with("////")) || t.starts_with("//!") {
                bad.push(format!("{rel}:{}: {t}", idx + 1));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "Doc comments outside crates/core/:\n{}",
        bad.join("\n")
    );
    Ok(())
}

#[test]
fn gate_ui_views_have_zero_forbidden_io_imports() -> GateResult {
    let root = workspace_root()?;
    let mut files = Vec::new();
    collect_files(&root.join("crates/ui/src/views"), &["rs"], &mut files);
    assert!(!files.is_empty());
    let mut bad = Vec::new();
    for path in files {
        let rel = rel_path(&root, &path);
        for (idx, line) in fs::read_to_string(&path)?.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for tok in FORBIDDEN_VIEW_TOKENS {
                if code.contains(tok) {
                    bad.push(format!("{rel}:{}: forbidden `{tok}`", idx + 1));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "UI view I/O violations:\n{}",
        bad.join("\n")
    );
    Ok(())
}

#[test]
fn gate_rules_md_budget_and_exact_mirror_sync() -> GateResult {
    let root = workspace_root()?;
    let rules = fs::read_to_string(root.join("RULES.md"))?;
    let mirror = fs::read_to_string(root.join(".agent/rules/anti-regression.md"))?;
    let lines = rules.lines().count();
    assert!(
        lines <= MAX_RULES_MD_LINES,
        "RULES.md is {lines} lines (max {MAX_RULES_MD_LINES})"
    );
    assert_eq!(rules, mirror, "RULES.md != .agent/rules/anti-regression.md");
    Ok(())
}

#[test]
fn gate_github_workflows_pin_actions_to_40_hex_shas() -> GateResult {
    let root = workspace_root()?;
    let mut files = Vec::new();
    collect_files(
        &root.join(".github/workflows"),
        &["yml", "yaml"],
        &mut files,
    );
    assert!(!files.is_empty());
    let mut bad = Vec::new();
    for path in files {
        let rel = rel_path(&root, &path);
        for (idx, line) in fs::read_to_string(&path)?.lines().enumerate() {
            let t = line.trim();
            let Some(val) = t
                .strip_prefix("- uses:")
                .or_else(|| t.strip_prefix("uses:"))
            else {
                continue;
            };
            let target = val
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            if target.starts_with("./") || target.starts_with("docker://") {
                continue;
            }
            let pinned = target.split_once('@').is_some_and(|(_, sha)| {
                sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
            });
            if !pinned {
                bad.push(format!("{rel}:{}: unpinned `{target}`", idx + 1));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "Unpinned GitHub Actions:\n{}",
        bad.join("\n")
    );
    Ok(())
}

#[test]
fn gate_workspace_version_matches_linux_metainfo_release() -> GateResult {
    let root = workspace_root()?;
    let cargo_toml = fs::read_to_string(root.join("Cargo.toml"))?;
    let cargo_ver = extract_workspace_version(&cargo_toml).ok_or("missing workspace version")?;
    let xml =
        fs::read_to_string(root.join("packaging/linux/io.github.meohunterr.yali.metainfo.xml"))?;
    let marker = "<release version=\"";
    let start = xml.find(marker).ok_or("missing <release>")? + marker.len();
    let end = xml[start..].find('"').ok_or("unterminated version")?;
    let meta_ver = &xml[start..start + end];
    assert_eq!(
        cargo_ver, meta_ver,
        "Cargo.toml ({cargo_ver}) != metainfo.xml ({meta_ver})"
    );
    Ok(())
}

#[test]
fn gate_windows_portable_static_crt_and_gui_subsystem() -> GateResult {
    let root = workspace_root()?;
    let cargo_cfg = fs::read_to_string(root.join(".cargo/config.toml"))?;
    assert!(
        cargo_cfg.contains("[target.x86_64-pc-windows-msvc]")
            && cargo_cfg.contains("target-feature=+crt-static"),
        ".cargo/config.toml must configure +crt-static for x86_64-pc-windows-msvc"
    );
    let ui_main = fs::read_to_string(root.join("crates/ui/src/main.rs"))?;
    assert!(
        ui_main.contains("windows_subsystem = \"windows\""),
        "crates/ui/src/main.rs must configure windows_subsystem = \"windows\""
    );
    let nsi = fs::read_to_string(root.join("packaging/windows/installer.nsi"))?;
    assert!(
        nsi.contains("RequestExecutionLevel user")
            && nsi.contains("MUI_ICON")
            && nsi.contains("Section \"Uninstall\""),
        "packaging/windows/installer.nsi must define a per-user MUI2 installer & uninstaller"
    );
    let ico = fs::read(root.join("packaging/windows/yali.ico"))?;
    assert!(
        ico.len() > 64 && &ico[0..4] == b"\x00\x00\x01\x00",
        "packaging/windows/yali.ico must be a valid Windows ICO asset"
    );
    Ok(())
}
