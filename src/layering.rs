//! Test-only: enforces the module dependency rules documented in lib.rs and
//! docs/ARCHITECTURE.md, so a forbidden `use crate::...` fails `cargo test --lib`
//! instead of eroding the layering unnoticed.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// (module, modules it may name through `crate::`). A module may always name itself.
/// Keep this table identical to the "Module layering" table in docs/ARCHITECTURE.md.
pub(crate) const ALLOWED: &[(&str, &[&str])] = &[
    // Leaves: depend on nothing in this crate.
    ("error", &[]),
    ("logging", &[]),
    ("game_id", &[]),
    // Portable logic: no Win32, no CLI, no game knowledge.
    ("engine", &["error", "logging"]),
    // The only home of `unsafe`: depends on engine abstractions, never on games or the CLI.
    ("platform", &["engine", "error", "logging"]),
    ("cli", &["error", "game_id"]),
    ("games", &["cli", "engine", "platform", "error", "game_id", "logging"]),
    ("ui", &["platform", "logging"]),
    ("app", &["cli", "error", "game_id", "games", "logging", "ui"]),
];

/// Files that are not part of any module above.
const EXEMPT: &[&str] = &["lib.rs", "main.rs", "layering.rs", "doc_contracts.rs"];

fn strip_comments(src: &str) -> String {
    src.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// Every module named through `crate::` (`crate::a::b`, `crate::{a, b::c}`,
/// and the `log_*!` macros, which live in `logging`).
fn crate_refs(src: &str) -> BTreeSet<String> {
    let text = strip_comments(src);
    let mut out = BTreeSet::new();
    let mut rest = text.as_str();
    while let Some(i) = rest.find("crate::") {
        let before = &rest[..i];
        let after = &rest[i + "crate::".len()..];
        rest = after;
        if before.ends_with('$') {
            continue; // `$crate::` inside a macro definition
        }
        let items: Vec<&str> = if let Some(group) = after.strip_prefix('{') {
            let end = group.find('}').unwrap_or(group.len());
            group[..end].split(',').collect()
        } else {
            vec![after]
        };
        for item in items {
            let ident: String = item.trim().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if ident.is_empty() || ident == "self" {
                continue;
            }
            out.insert(if ident.starts_with("log_") { "logging".to_string() } else { ident });
        }
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn modules_only_depend_on_what_the_architecture_allows() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);

    let mut violations = Vec::new();
    for file in files {
        let rel = file.strip_prefix(&src).unwrap();
        let first = rel.components().next().unwrap().as_os_str().to_string_lossy().into_owned();
        if EXEMPT.contains(&first.as_str()) {
            continue;
        }
        let module = first.trim_end_matches(".rs").to_string();
        let Some((_, allowed)) = ALLOWED.iter().find(|(m, _)| *m == module) else {
            violations.push(format!("{}: module `{module}` is not in the ALLOWED table", rel.display()));
            continue;
        };
        for dep in crate_refs(&fs::read_to_string(&file).unwrap()) {
            let known = ALLOWED.iter().any(|(m, _)| *m == dep);
            if !known {
                violations.push(format!("{}: `crate::{dep}` is not a known module", rel.display()));
            } else if dep != module && !allowed.contains(&dep.as_str()) {
                violations.push(format!("{}: `{module}` must not depend on `{dep}`", rel.display()));
            }
        }
    }
    assert!(violations.is_empty(), "layering violations:\n  {}\nFix: remove the import. If the dependency is intended, change ALLOWED and the table in docs/ARCHITECTURE.md#module-contracts (a test keeps them equal).", violations.join("\n  "));
}

#[test]
fn engine_and_leaves_never_mention_the_windows_api() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for module in ["engine", "error", "logging", "game_id", "cli"] {
        let mut files = Vec::new();
        let dir = src.join(module);
        if dir.is_dir() {
            rust_files(&dir, &mut files);
        } else {
            files.push(src.join(format!("{module}.rs")));
        }
        for file in files {
            if file.file_name().is_some_and(|n| n == "wide.rs") {
                continue; // cfg(windows) UTF-16 helpers, pure data conversion
            }
            let text = strip_comments(&fs::read_to_string(&file).unwrap());
            assert!(
                !text.contains("windows_sys"),
                "{} must stay portable: Win32 belongs in src/platform/ (docs/adr/0002-engine-platform-split.md)",
                file.display()
            );
            assert!(
                !text.contains("unsafe "),
                "{} must not contain unsafe: move the FFI call to src/platform/",
                file.display()
            );
        }
    }
}

#[test]
fn crate_refs_understands_groups_macros_and_paths() {
    let refs = crate_refs(
        "use crate::error::Error;\nuse crate::{log_debug, engine::pe, self};\n// crate::ui\n\
         macro_rules! m { () => { $crate::games::x } }\nlet _ = crate::cli::parse;",
    );
    let got: Vec<&str> = refs.iter().map(String::as_str).collect();
    assert_eq!(got, ["cli", "engine", "error", "logging"]);
}

/// Production code of `file`: everything before its `#[cfg(test)]` section, without comments.
fn production_text(file: &Path) -> String {
    let text = fs::read_to_string(file).unwrap();
    let end = text.find("#[cfg(test)]").unwrap_or(text.len());
    strip_comments(&text[..end])
}

fn production_files() -> Vec<std::path::PathBuf> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    files.retain(|f| {
        let name = f.file_name().unwrap().to_string_lossy();
        !EXEMPT.contains(&name.as_ref())
    });
    files
}

/// The program is a single-threaded, synchronous command: no background work, no
/// network, no hidden shared state (docs/ARCHITECTURE.md#side-effects-and-lifecycle).
#[test]
fn no_background_threads_network_or_global_state() {
    let mut violations = Vec::new();
    for file in production_files() {
        let is_logging = file.file_name().is_some_and(|n| n == "logging.rs");
        for (n, line) in production_text(&file).lines().enumerate() {
            let t = line.trim_start();
            let at = format!("{}:{}", file.file_name().unwrap().to_string_lossy(), n + 1);
            for banned in [
                "thread::spawn",
                "thread::Builder",
                "TcpStream",
                "UdpSocket",
                "reqwest",
                "tokio",
                "static mut",
                "lazy_static",
                "thread_local!",
            ] {
                if line.contains(banned) {
                    violations.push(format!("{at}: `{banned}`"));
                }
            }
            if (t.starts_with("static ") || t.starts_with("pub static ")) && !is_logging {
                violations.push(format!("{at}: global state outside logging.rs"));
            }
        }
    }
    assert!(violations.is_empty(), "side-effect violations:\n  {}\nFix: see docs/adr/0005-synchronous-single-process.md; pass state as arguments instead of a static.", violations.join("\n  "));
}

/// Files are changed only through `engine::fsutil` (atomic, backed up) or by the
/// logger; everything else is read-only on the filesystem.
#[test]
fn filesystem_writes_go_through_fsutil() {
    let mut violations = Vec::new();
    for file in production_files() {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        if name == "fsutil.rs" || name == "logging.rs" {
            continue;
        }
        let text = production_text(&file);
        for banned in
            ["fs::write(", "File::create(", "fs::rename(", "fs::remove_file(", "fs::copy(", "OpenOptions", "create_dir"]
        {
            if text.contains(banned) {
                violations.push(format!("{name}: `{banned}`"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "write outside fsutil:\n  {}\nFix: add a helper to src/engine/fsutil.rs (docs/adr/0004-file-safety.md).",
        violations.join("\n  ")
    );
}

/// Every `unsafe` use in `platform/` states why it is sound, on the same line or
/// in the three lines above it. (The compiler already rejects `unsafe` elsewhere
/// through `#![deny(unsafe_code)]`.)
#[test]
fn every_unsafe_block_has_a_safety_comment() {
    let platform = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform");
    let mut files = Vec::new();
    rust_files(&platform, &mut files);
    let mut missing = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if code.contains("unsafe {") || code.contains("unsafe fn") {
                let from = i.saturating_sub(3);
                if !lines[from..=i].iter().any(|l| l.contains("SAFETY:")) {
                    missing.push(format!("{}:{}", file.file_name().unwrap().to_string_lossy(), i + 1));
                }
            }
        }
    }
    assert!(missing.is_empty(), "unsafe without a `// SAFETY:` comment: {missing:?}\nFix: add `// SAFETY: <why this call is sound>` on or just above it.");
}

/// User-visible output goes through `ui` (so `--no-dialog` and the GUI build
/// behave consistently) and diagnostics through `logging`.
#[test]
fn output_goes_through_ui_or_logging() {
    let mut violations = Vec::new();
    for file in production_files() {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        if name == "ui.rs" {
            continue;
        }
        let text = production_text(&file);
        for banned in ["println!(", "eprintln!(", "print!(", "eprint!(", "dbg!("] {
            if text.contains(banned) {
                violations.push(format!("{name}: `{banned}`"));
            }
        }
    }
    assert!(violations.is_empty(), "print outside ui:\n  {}\nFix: use log_info!/log_warn! for diagnostics or ui::notice/print_info for user output.", violations.join("\n  "));
}

// ---- Cycles --------------------------------------------------------------------

use std::collections::BTreeMap;

type Graph = BTreeMap<String, BTreeSet<String>>;

/// Returns one cycle (as a path ending where it started), if the graph has any.
fn find_cycle(graph: &Graph) -> Option<Vec<String>> {
    fn visit(n: &str, graph: &Graph, path: &mut Vec<String>, done: &mut BTreeSet<String>) -> Option<Vec<String>> {
        if let Some(i) = path.iter().position(|p| p == n) {
            let mut cycle = path[i..].to_vec();
            cycle.push(n.to_string());
            return Some(cycle);
        }
        if done.contains(n) {
            return None;
        }
        path.push(n.to_string());
        for next in graph.get(n).into_iter().flatten() {
            if let Some(c) = visit(next, graph, path, done) {
                return Some(c);
            }
        }
        path.pop();
        done.insert(n.to_string());
        None
    }
    let mut done = BTreeSet::new();
    graph.keys().find_map(|n| visit(n, graph, &mut Vec::new(), &mut done))
}

fn graph_of(edges: &[(&str, &[&str])]) -> Graph {
    edges.iter().map(|(n, deps)| (n.to_string(), deps.iter().map(|d| d.to_string()).collect())).collect()
}

#[test]
fn cycle_finder_finds_cycles_and_accepts_dags() {
    assert_eq!(find_cycle(&graph_of(&[("a", &["b"]), ("b", &["c"]), ("c", &["a"])])).map(|c| c.len()), Some(4));
    assert!(find_cycle(&graph_of(&[("a", &["b", "c"]), ("b", &["c"]), ("c", &[])])).is_none());
    assert!(find_cycle(&graph_of(&[("a", &["a"])])).is_some());
}

/// The allowed-dependency table must itself be acyclic: adding an edge that closes
/// a loop between layers is an architectural change, not a tweak.
#[test]
fn layer_table_has_no_cycles() {
    let graph: Graph = ALLOWED
        .iter()
        .map(|(m, deps)| (m.to_string(), deps.iter().filter(|d| *d != m).map(|d| d.to_string()).collect()))
        .collect();
    if let Some(cycle) = find_cycle(&graph) {
        panic!(
            "layers form a cycle: {}\nFix: break the loop; layers must depend in one direction only.",
            cycle.join(" -> ")
        );
    }
}

/// Inside `engine/`, `games/` and `platform/`, files must not import each other in a loop
/// (`crate::<module>::<file>` or `super::<file>`). Needs no table: any cycle fails.
#[test]
fn files_inside_a_module_do_not_form_cycles() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for module in ["engine", "games", "platform"] {
        let mut files: Vec<(String, String)> = Vec::new();
        for entry in fs::read_dir(src.join(module)).unwrap() {
            let path = entry.unwrap().path();
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            if stem != "mod" && path.extension().is_some_and(|e| e == "rs") {
                files.push((stem, production_text(&path)));
            }
        }
        let names: BTreeSet<String> = files.iter().map(|(n, _)| n.clone()).collect();
        let mut graph = Graph::new();
        for (name, text) in &files {
            let mut deps = BTreeSet::new();
            for prefix in [format!("crate::{module}::"), "super::".to_string()] {
                for chunk in text.split(prefix.as_str()).skip(1) {
                    let ident: String = chunk.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    if names.contains(&ident) && ident != *name {
                        deps.insert(ident);
                    }
                }
            }
            graph.insert(name.clone(), deps);
        }
        if let Some(cycle) = find_cycle(&graph) {
            panic!("files in `{module}` import each other in a loop: {}\nFix: move the shared piece into its own file that both import.", cycle.join(" -> "));
        }
    }
}

// ---- Critical behaviour keeps its tests ----------------------------------------

/// Files that may have no `#[test]`, each with the reason. Everything else under
/// `engine/` must have tests, because that is where decisions are made (docs/adr/0002).
const UNTESTED_ON_PURPOSE: &[(&str, &str)] = &[
    ("engine/mod.rs", "module list only"),
    ("engine/memory.rs", "trait definition only; implemented by fakes in other tests and by platform"),
    ("engine/wide.rs", "UTF-16 conversion used only by Windows bindings"),
];

#[test]
fn engine_files_have_tests() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src.join("engine"), &mut files);
    let mut missing = Vec::new();
    for file in files {
        let rel = file.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
        let exempt = UNTESTED_ON_PURPOSE.iter().any(|(f, _)| *f == rel);
        if !exempt && !fs::read_to_string(&file).unwrap().contains("#[test]") {
            missing.push(rel);
        }
    }
    for must in ["cli.rs", "error.rs", "game_id.rs", "logging.rs"] {
        if !fs::read_to_string(src.join(must)).unwrap().contains("#[test]") {
            missing.push(must.to_string());
        }
    }
    assert!(
        missing.is_empty(),
        "no tests in: {missing:?}\nFix: add tests, or (only for code that cannot be tested off Windows) list the file in UNTESTED_ON_PURPOSE with the reason."
    );
}

// ---- Dependencies ---------------------------------------------------------------

/// The dependency list is deliberately short (docs/SECURITY.md, AGENTS.md). Adding a
/// crate means adding an ADR, then extending this list.
const ALLOWED_DEPENDENCIES: &[&str] = &["memchr", "rusqlite", "serde_json", "windows-sys"];

#[test]
fn dependencies_are_the_approved_ones() {
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let mut found = BTreeSet::new();
    let mut in_deps = false;
    for line in manifest.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            // `[dependencies]`, `[dev-dependencies]`, `[target.'cfg(windows)'.dependencies.windows-sys]`
            in_deps = t.ends_with("dependencies]");
            if let Some(name) = t.strip_suffix(']').and_then(|h| h.split("dependencies.").nth(1)) {
                found.insert(name.to_string());
            }
        } else if in_deps && !t.is_empty() && !t.starts_with('#') {
            if let Some(name) = t.split(['=', ' ']).next() {
                found.insert(name.to_string());
            }
        }
    }
    let expected: BTreeSet<String> = ALLOWED_DEPENDENCIES.iter().map(|d| d.to_string()).collect();
    assert_eq!(
        found, expected,
        "dependency set changed\nFix: write an ADR in docs/adr/ explaining why the crate is needed, then update ALLOWED_DEPENDENCIES and docs/ARCHITECTURE.md."
    );
}
