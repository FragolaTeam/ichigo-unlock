//! Test-only: keeps docs/GAME_SUPPORT.md (the user-facing contract) in agreement
//! with the code. A mismatch fails `cargo test --lib`, so the docs cannot drift.

use std::collections::BTreeSet;

use crate::cli::{MAX_INIT_DELAY_MS, MAX_REFRESH_MS, MIN_REFRESH_MS};
use crate::error::tests::contract_rows;
use crate::game_id::GameId;

const GAME_SUPPORT: &str = include_str!("../docs/GAME_SUPPORT.md");

fn table_rows(section_start: &str) -> Vec<Vec<String>> {
    let body = GAME_SUPPORT.split(section_start).nth(1).unwrap_or_else(|| panic!("`{section_start}` not found"));
    body.lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2) // header + separator
        .map(|l| l.trim_matches('|').split('|').map(|c| c.trim().to_string()).collect())
        .collect()
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "Yes"
    } else {
        "No"
    }
}

#[test]
fn summary_table_matches_the_game_registry() {
    let rows = table_rows("## Summary");
    assert_eq!(rows.len(), GameId::ALL.len(), "one row per GameId");
    for g in GameId::ALL {
        let row = rows
            .iter()
            .find(|r| r[1] == format!("`{}`", g.id()))
            .unwrap_or_else(|| panic!("{} missing from the summary table", g.id()));
        let inputs = g.run_inputs();
        assert_eq!(row[0], g.display_name(), "display name of {}", g.id());
        assert_eq!(row[4], yes_no(inputs.game_path), "game_path column of {}", g.id());
        assert_eq!(row[5], yes_no(inputs.delays), "delays column of {}", g.id());
    }
}

#[test]
fn exit_code_table_lists_exactly_the_codes_the_errors_use() {
    let documented: BTreeSet<i32> =
        table_rows("## Exit codes").iter().map(|r| r[0].trim_matches('`').parse().unwrap()).collect();
    let used: BTreeSet<i32> = contract_rows().iter().map(|(e, _, _)| e.exit_code()).chain([0]).collect();
    assert_eq!(documented, used);
}

#[test]
fn documented_limits_are_the_enforced_ones() {
    assert!(GAME_SUPPORT.contains(&format!("{MIN_REFRESH_MS}–{MAX_REFRESH_MS} ms")), "refresh range");
    assert!(GAME_SUPPORT.contains(&format!("{MAX_INIT_DELAY_MS} ms")), "init delay cap");
}

// ---- Every path and link in the documentation must exist ---------------------

fn markdown_files() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = ["AGENTS.md", "README.md", "CONTRIBUTING.md"].iter().map(|f| root.join(f)).collect();
    for dir in [root.join("docs"), root.join("docs/adr")] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            files.extend(entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")));
        }
    }
    files
}

/// Backticked repository paths (`src/...`, `docs/...`, `scripts/...`) and relative
/// markdown links must point at something that exists, so documentation cannot
/// silently refer to renamed or deleted files.
#[test]
fn documentation_references_existing_files() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut broken = Vec::new();
    for file in markdown_files() {
        let text = std::fs::read_to_string(&file).unwrap();
        let shown = file.strip_prefix(root).unwrap().display().to_string();
        for (i, span) in text.split('`').enumerate() {
            let path = span.split('#').next().unwrap_or("");
            let is_repo_path = ["src/", "docs/", "scripts/", ".github"].iter().any(|p| path.starts_with(p));
            let checkable = i % 2 == 1 && is_repo_path && !path.contains(|c: char| " *<>{}:".contains(c));
            if checkable && !root.join(path.trim_end_matches('/')).exists() {
                broken.push(format!("{shown}: `{path}`"));
            }
        }
        for chunk in text.split("](").skip(1) {
            let target = chunk.split(')').next().unwrap_or("");
            let path = target.split('#').next().unwrap_or("");
            if path.is_empty() || path.contains("://") || path.starts_with("mailto:") {
                continue;
            }
            if !file.parent().unwrap().join(path).exists() {
                broken.push(format!("{shown}: link ({target})"));
            }
        }
    }
    assert!(broken.is_empty(), "documentation points at missing files:\n  {}", broken.join("\n  "));
}

// ---- Architecture documentation versus the rules ----------------------------------

/// The "Module contracts" table in ARCHITECTURE.md and `layering::ALLOWED` are one
/// rule written twice; they must say the same thing.
#[test]
fn architecture_table_matches_the_layer_rules() {
    let text =
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/ARCHITECTURE.md")).unwrap();
    let section = text.split("## Module contracts").nth(1).expect("Module contracts section");
    let ticks = |cell: &str| -> BTreeSet<String> { cell.split('`').skip(1).step_by(2).map(str::to_string).collect() };
    let mut documented = std::collections::BTreeMap::new();
    for line in section.lines().skip_while(|l| !l.starts_with('|')).take_while(|l| l.starts_with('|')).skip(2) {
        let cells: Vec<&str> = line.trim_matches('|').split('|').collect();
        for module in ticks(cells[0]) {
            documented.insert(module, ticks(cells[2]));
        }
    }
    for (module, deps) in crate::layering::ALLOWED {
        let want: BTreeSet<String> = deps.iter().map(|d| d.to_string()).collect();
        assert_eq!(
            documented.get(*module),
            Some(&want),
            "ARCHITECTURE.md row for `{module}` differs from layering::ALLOWED"
        );
    }
    assert_eq!(
        documented.len(),
        crate::layering::ALLOWED.len(),
        "ARCHITECTURE.md lists a module ALLOWED does not know"
    );
}

/// The "FPS cap" column of the summary table is what `GameId::effective_fps` does.
#[test]
fn documented_fps_caps_match_effective_fps() {
    for row in table_rows("## Summary") {
        let g = GameId::ALL.iter().copied().find(|g| row[1] == format!("`{}`", g.id())).unwrap();
        match row[6].trim_end_matches('*').parse::<u32>() {
            Ok(cap) => {
                assert_eq!(g.effective_fps(cap + 1000), cap, "{} cap", g.id());
                assert_eq!(g.effective_fps(30), 30, "{} below the cap", g.id());
            }
            Err(_) => assert_eq!(g.effective_fps(144), 144, "{} is documented as uncapped ({})", g.id(), row[6]),
        }
    }
}
