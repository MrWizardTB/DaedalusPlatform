//! Puts every icon of `assets/icons` into the program.

use std::fmt::Write;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons");
    let mut out = String::from("pub const ICONS: &[(&str, &str, &[u8])] = &[\n");
    for set in ["ui", "pair"] {
        let dir = root.join(set);
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .expect("icons")
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "svg")) {
            let name = f.file_stem().and_then(|n| n.to_str()).expect("a name");
            writeln!(
                out,
                "(\"{set}\", \"{name}\", include_bytes!({:?})),",
                f.display().to_string()
            )
            .expect("written");
        }
    }
    out.push_str("];\n");
    let to = Path::new(&std::env::var("OUT_DIR").expect("cargo")).join("icons.rs");
    std::fs::write(to, out).expect("written");
}
