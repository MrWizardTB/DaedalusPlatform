//! The rules that keep the platform a platform.

use std::path::{Path, PathBuf};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("has a parent")
        .to_path_buf()
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("reads").flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// The code of a crate, without comments and tests.
fn code(name: &str) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    sources(&crates().join(name).join("src"), &mut files);
    assert!(!files.is_empty(), "{name} has sources");
    files
        .into_iter()
        .map(|f| {
            let text = std::fs::read_to_string(&f).expect("reads");
            let text = text.split("#[cfg(test)]").next().unwrap_or_default();
            let kept: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
            (f, kept.join("\n"))
        })
        .collect()
}

/// Languages and their tools come from plugins only.
#[test]
fn the_platform_knows_no_language() {
    let names = [
        "javascript",
        "typescript",
        "html",
        "css",
        "npm",
        "nodejs",
        "node_modules",
        "react",
        "python",
        "rust",
        "cargo",
        "java",
        "kotlin",
        "golang",
    ];
    for c in ["daedalus-text", "daedalus-platform", "daedalus-ui"] {
        for (file, text) in code(c) {
            let text = text.to_lowercase();
            for word in text.split(|c: char| !c.is_alphanumeric() && c != '_') {
                assert!(!names.contains(&word), "{} speaks of {word}", file.display());
            }
        }
    }
}

/// text ← platform ← ui, and never back.
#[test]
fn lower_crates_do_not_know_higher_ones() {
    let rules: [(&str, &[&str]); 2] = [
        (
            "daedalus-text",
            &[
                "daedalus_platform",
                "daedalus_ui",
                "egui",
                "std::fs",
                "std::process",
                "std::net",
            ],
        ),
        ("daedalus-platform", &["daedalus_ui", "egui"]),
    ];
    for (c, forbidden) in rules {
        for (file, text) in code(c) {
            for f in forbidden {
                assert!(!text.contains(f), "{} uses {f}", file.display());
            }
        }
    }
}

/// Programs start through `process`, which sets their folder and environment.
#[test]
fn programs_start_in_one_place() {
    for c in ["daedalus-platform", "daedalus-ui"] {
        for (file, text) in code(c) {
            // `env` asks the login shell for the PATH, before anything can run.
            if !file.ends_with("process.rs") && !file.ends_with("env.rs") {
                assert!(!text.contains("Command::new("), "{}", file.display());
            }
        }
    }
}
