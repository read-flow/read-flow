//! Zips an unzipped EPUB directory into an EPUB archive.
//!
//! Shared by the build script, which bundles `showcase/`, and the crate's
//! tests.

use std::io;
use std::io::Cursor;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use zip::CompressionMethod;
use zip::DateTime;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const MIMETYPE: &str = "mimetype";

/// Zip the EPUB source directory `dir` into the bytes of an EPUB archive.
///
/// The `mimetype` file comes first and uncompressed, as EPUB requires. The
/// other files follow in path order with fixed timestamps, so the same source
/// always gives the same bytes. Hidden files, such as `.DS_Store`, are left
/// out.
pub fn bundle(dir: &Path) -> io::Result<Vec<u8>> {
    let mut files = source_files(dir, dir)?;
    files.sort();
    let (mimetype, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|name| name == MIMETYPE);
    let options = SimpleFileOptions::default()
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    mimetype
        .iter()
        .map(|name| (name, options.compression_method(CompressionMethod::Stored)))
        .chain(rest.iter().map(|name| {
            (
                name,
                options.compression_method(CompressionMethod::Deflated),
            )
        }))
        .try_for_each(|(name, options)| {
            zip.start_file(name.as_str(), options)?;
            zip.write_all(&std::fs::read(dir.join(name))?)
        })?;
    Ok(zip.finish()?.into_inner())
}

/// Paths of the files under `dir`, relative to `root` with `/` separators.
fn source_files(root: &Path, dir: &Path) -> io::Result<Vec<String>> {
    std::fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .filter(|path| !is_hidden(path))
        .try_fold(Vec::new(), |mut files, path: io::Result<PathBuf>| {
            let path = path?;
            if path.is_dir() {
                files.extend(source_files(root, &path)?);
            } else {
                files.push(relative_name(root, &path));
            }
            Ok(files)
        })
}

fn is_hidden(path: &io::Result<PathBuf>) -> bool {
    path.as_ref().is_ok_and(|path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
    })
}

fn relative_name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
