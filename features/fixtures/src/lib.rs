//! Test fixtures shared by the workspace's crates.
//!
//! `showcase/` holds the unzipped source of the showcase EPUB: one book with
//! every EPUB feature the readers support, each chapter describing what it
//! should look like. Edit or extend it there; the build script zips it to
//! [`SHOWCASE_EPUB`] and copies it to `target/fixtures/showcase.epub` for
//! opening by hand.

use std::path::Path;

#[cfg(test)]
mod bundle;

/// Path of the showcase EPUB built from `showcase/`.
pub const SHOWCASE_EPUB: &str = concat!(env!("OUT_DIR"), "/showcase.epub");

/// Path of the showcase EPUB built from `showcase/`.
pub fn showcase_epub() -> &'static Path {
    Path::new(SHOWCASE_EPUB)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::io::Read;
    use std::path::PathBuf;

    use zip::CompressionMethod;
    use zip::ZipArchive;

    use super::*;

    fn source() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("showcase")
    }

    fn archive(bytes: Vec<u8>) -> ZipArchive<Cursor<Vec<u8>>> {
        ZipArchive::new(Cursor::new(bytes)).expect("a zip archive")
    }

    #[test]
    fn mimetype_is_the_first_entry_and_stored_uncompressed() {
        let mut zip = archive(bundle::bundle(&source()).unwrap());
        let mut first = zip.by_index(0).unwrap();
        assert_eq!(first.name(), "mimetype");
        assert_eq!(first.compression(), CompressionMethod::Stored);
        let mut text = String::new();
        first.read_to_string(&mut text).unwrap();
        assert_eq!(text, "application/epub+zip");
    }

    #[test]
    fn every_source_file_is_in_the_archive() {
        let zip = archive(bundle::bundle(&source()).unwrap());
        let names: Vec<&str> = zip.file_names().collect();
        for expected in [
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/css/style.css",
            "OEBPS/images/cover.png",
            "OEBPS/text/text.xhtml",
        ] {
            assert!(
                names.contains(&expected),
                "{expected} missing from {names:?}"
            );
        }
    }

    #[test]
    fn bundling_twice_gives_the_same_bytes() {
        assert_eq!(
            bundle::bundle(&source()).unwrap(),
            bundle::bundle(&source()).unwrap()
        );
    }

    #[test]
    fn the_built_showcase_is_the_bundled_source() {
        let built = std::fs::read(showcase_epub()).expect("the build script wrote the EPUB");
        assert_eq!(built, bundle::bundle(&source()).unwrap());
    }
}
