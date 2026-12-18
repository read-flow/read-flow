/// Extract the directory portion of a zip path.
///
/// `"OEBPS/Text/ch1.xhtml"` → `"OEBPS/Text"`
/// `"ch1.xhtml"` → `""`
pub(crate) fn base_dir(href: &str) -> &str {
    match href.rfind('/') {
        Some(pos) => &href[..pos],
        None => "",
    }
}

/// Resolve a relative href against a base directory, handling `../` segments.
///
/// Data URLs (`data:...`) are returned unchanged — they carry their own payload
/// and must not be path-joined with a base directory.
///
/// Both `base` and the return value use `/` separators (zip paths).
pub(crate) fn resolve_href(base: &str, relative: &str) -> String {
    if relative.starts_with("data:") {
        return relative.to_string();
    }

    if let Some(stripped) = relative.strip_prefix('/') {
        return stripped.to_string();
    }

    let mut segments: Vec<&str> = if base.is_empty() {
        Vec::new()
    } else {
        base.split('/').collect()
    };

    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }

    segments.join("/")
}

#[cfg(test)]
mod tests {
    use assert4rs::Assert;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("OEBPS/Text/ch1.xhtml", "OEBPS/Text")]
    #[case("ch1.xhtml", "")]
    #[case("OEBPS/content.opf", "OEBPS")]
    #[case("a/b/c/d.html", "a/b/c")]
    fn test_base_dir(#[case] href: &str, #[case] expected: &str) {
        Assert::that(base_dir(href)).is(expected);
    }

    #[rstest]
    #[case("OEBPS/Text", "image.png", "OEBPS/Text/image.png")]
    #[case("OEBPS/Text", "../Images/cover.png", "OEBPS/Images/cover.png")]
    #[case("OEBPS/Text", "../../root.png", "root.png")]
    #[case("", "image.png", "image.png")]
    #[case("OEBPS", "./chapter1.xhtml", "OEBPS/chapter1.xhtml")]
    #[case("OEBPS/Text", "/absolute/path.png", "absolute/path.png")]
    #[case(
        "OEBPS/html",
        "data:image/png;base64,abc123",
        "data:image/png;base64,abc123"
    )]
    #[case("", "data:image/svg+xml;base64,xyz", "data:image/svg+xml;base64,xyz")]
    fn test_resolve_href(#[case] base: &str, #[case] relative: &str, #[case] expected: &str) {
        Assert::that(resolve_href(base, relative)).is(expected);
    }
}
