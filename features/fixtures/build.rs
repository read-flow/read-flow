//! Zips `showcase/` into the showcase EPUB: into `OUT_DIR` for the crate's
//! `SHOWCASE_EPUB` path, and into `target/fixtures/` for opening by hand.

use std::path::Path;
use std::path::PathBuf;

#[path = "src/bundle.rs"]
mod bundle;

fn main() {
    println!("cargo::rerun-if-changed=showcase");
    println!("cargo::rerun-if-changed=src/bundle.rs");

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("showcase");
    let epub = bundle::bundle(&source).expect("bundle the showcase EPUB");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set"));
    std::fs::write(out_dir.join("showcase.epub"), &epub).expect("write the showcase EPUB");

    if let Some(target) = target_dir(&out_dir) {
        let fixtures = target.join("fixtures");
        if std::fs::create_dir_all(&fixtures).is_ok() {
            let _ = std::fs::write(fixtures.join("showcase.epub"), &epub);
        }
    }
}

/// The target directory holding `out_dir`, which lies under
/// `<target>/<profile>/build/`.
fn target_dir(out_dir: &Path) -> Option<&Path> {
    out_dir
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))?
        .parent()?
        .parent()
}
